//! Torrent/magnet downloads through a lazily created librqbit `Session`.
//!
//! Mirrors the Maglev engine's approach: `AddTorrent::from_url` for magnets,
//! `list_only` to preview the file list, `only_files` to pick a subset and
//! `overwrite: true` to reuse on-disk files. A poll task mirrors live state
//! into the queue database and emits the same engine events as HTTP
//! downloads, so the UI, scheduler and concurrency clamp treat both
//! equally. Session pauses/resumes go through `Session::pause/unpause`.

use crate::{Engine, Error, Event, Source};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

impl Engine {
    /// Create (or return) the shared librqbit session. DHT state persists
    /// next to the queue database so peer discovery survives restarts.
    pub(crate) async fn torrent_session(&self) -> Result<Arc<librqbit::Session>, Error> {
        let existing = self.torrent.lock().unwrap().clone();
        if let Some(s) = existing {
            return Ok(s);
        }
        let dht_dir = self
            .db_path
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .join("dht");
        std::fs::create_dir_all(&dht_dir)
            .map_err(|e| Error::Other(format!("dht dir: {e}")))?;
        let dht_cfg = librqbit::dht::DhtPersistenceConfig {
            config_filename: Some(dht_dir.join("dht.json")),
            ..Default::default()
        };
        let opts = librqbit::SessionOptions {
            dht: Some(librqbit::DhtSessionConfig {
                persistence: Some(dht_cfg),
                ..Default::default()
            }),
            ..Default::default()
        };
        let session = librqbit::Session::new_with_opts(self.download_dir.clone(), opts)
            .await
            .map_err(|e| Error::Other(format!("torrent session: {e}")))?;
        *self.torrent.lock().unwrap() = Some(session.clone());
        Ok(session)
    }

    /// Start a Magnet or TorrentFile item on the session.
    pub async fn start_torrent(
        &self,
        id: Uuid,
        item: crate::DownloadItem,
        _magnet: String,
        _client: reqwest::Client,
    ) -> Result<(), Error> {
        let session = self.torrent_session().await?;
        // Build the AddTorrent twice: list_only consumes the first copy.
        let make_add = |src: &Source| match src {
            Source::Magnet { uri } => Ok(librqbit::AddTorrent::from_url(uri.clone())),
            Source::TorrentFile { path } => {
                let bytes = std::fs::read(path)
                    .map_err(|e| Error::Other(format!("open .torrent: {e}")))?;
                Ok(librqbit::AddTorrent::from_bytes(bytes))
            }
            _ => Err(Error::Other("not a torrent source".into())),
        };
        let add = make_add(&item.source)?;
        // list_only first: name + info_hash + total without starting anything.
        let list_opts = librqbit::AddTorrentOptions {
            list_only: true,
            ..Default::default()
        };
        let resp = session
            .add_torrent(make_add(&item.source)?, Some(list_opts))
            .await
            .map_err(|e| Error::Other(format!("torrent metadata: {e}")))?;
        let (info_hash, name, total_bytes) = match resp {
            librqbit::AddTorrentResponse::ListOnly(r) => {
                let name = r
                    .info
                    .name()
                    .map(|n| n.into_owned())
                    .unwrap_or_else(|| "torrent".to_string());
                let total = r.info.lengths().total_length();
                (r.info_hash.as_string(), name, total)
            }
            librqbit::AddTorrentResponse::AlreadyManaged(_, _) => {
                return Err(Error::Other("torrent already in session".into()));
            }
            librqbit::AddTorrentResponse::Added(..) => {
                return Err(Error::Other("unexpected added response in list mode".into()));
            }
        };
        self.torrent_ids
            .lock()
            .unwrap()
            .insert(info_hash.clone(), id);
        {
            let conn = self.db.lock().unwrap();
            conn.execute(
                "UPDATE queue SET state='running', total=?2, out_path=?3, fail_reason='' WHERE id=?1",
                rusqlite::params![
                    id.to_string(),
                    total_bytes as i64,
                    self.download_dir.join(&name).display().to_string()
                ],
            )?;
        }
        self.emit(Event::Started { id });

        // Add for real: only_files picks the subset, overwrite reuses files.
        let only_files = item.opts.only_files.clone();
        let add_opts = librqbit::AddTorrentOptions {
            paused: false,
            overwrite: true,
            only_files,
            ..Default::default()
        };
        let added = session
            .add_torrent(add, Some(add_opts))
            .await
            .map_err(|e| Error::Other(format!("add torrent: {e}")))?;
        let handle = match added {
            librqbit::AddTorrentResponse::Added(_, h) => h,
            librqbit::AddTorrentResponse::AlreadyManaged(_, h) => h,
            librqbit::AddTorrentResponse::ListOnly(_) => {
                return Err(Error::Other("unexpected list response".into()));
            }
        };

        // Poll task: mirror live state into the queue + emit events.
        let db_path = self.db_path.clone();
        let events = self.events.clone();
        let dl_dir = self.download_dir.clone();
        let id_c = id;
        let hash_c = info_hash;
        let name_c = name;
        let total_c = total_bytes;
        let session_c = session.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(2));
            loop {
                tick.tick().await;
                let idx = match librqbit::api::TorrentIdOrHash::parse(&hash_c) {
                    Ok(i) => i,
                    Err(_) => continue,
                };
                let Some(h) = session_c.get(idx) else { continue };
                let stats = h.stats();
                let paused = h.is_paused();
                let done = stats.progress_bytes;
                let total = stats.total_bytes.max(total_c);
                if let Ok(conn) = rusqlite::Connection::open(&db_path) {
                    let _ = conn.execute(
                        "UPDATE queue SET bytes_done=?1, total=?2 WHERE id=?3",
                        rusqlite::params![done as i64, total as i64, id_c.to_string()],
                    );
                }
                let _ = events.send(Event::Progress {
                    id: id_c,
                    bytes: done,
                    total: Some(total),
                    speed_bps: 0,
                    eta_secs: None,
                });
                if stats.finished {
                    if let Ok(conn) = rusqlite::Connection::open(&db_path) {
                        let _ = conn.execute(
                            "UPDATE queue SET state='completed', bytes_done=?1 WHERE id=?2",
                            rusqlite::params![total as i64, id_c.to_string()],
                        );
                        let _ = conn.execute(
                            "INSERT INTO history(url, filename, bytes, state, finished_at) VALUES (?1,?2,?3,'completed',?4)",
                            rusqlite::params![hash_c, name_c, total as i64, crate::now_iso()],
                        );
                    }
                    let _ = events.send(Event::Completed {
                        id: id_c,
                        path: dl_dir.join(&name_c).display().to_string(),
                        bytes: total,
                    });
                    return;
                }
                if paused {
                    if let Ok(conn) = rusqlite::Connection::open(&db_path) {
                        let _ = conn.execute(
                            "UPDATE queue SET state='paused' WHERE id=?1",
                            rusqlite::params![id_c.to_string()],
                        );
                    }
                    let _ = events.send(Event::Paused { id: id_c });
                }
            }
        });
        Ok(())
    }

    /// Pause a torrent item in the session (no-op if unknown to librqbit).
    pub(crate) async fn pause_torrent(&self, id: Uuid) -> Result<(), Error> {
        let hash = self.hash_of(id);
        if let Some(hash) = hash {
            let session = self.torrent.lock().unwrap().clone();
            if let Some(s) = session {
                if let Ok(idx) = librqbit::api::TorrentIdOrHash::parse(&hash) {
                    if let Some(h) = s.get(idx) {
                        let _ = s.pause(&h).await;
                    }
                }
            }
        }
        Ok(())
    }

    /// Resume a torrent item in the session.
    pub(crate) async fn resume_torrent(&self, id: Uuid) -> Result<(), Error> {
        let hash = self.hash_of(id);
        if let Some(hash) = hash {
            let session = self.torrent.lock().unwrap().clone();
            if let Some(s) = session {
                if let Ok(idx) = librqbit::api::TorrentIdOrHash::parse(&hash) {
                    if let Some(h) = s.get(idx) {
                        let _ = s.unpause(&h).await;
                    }
                }
            }
        }
        Ok(())
    }

    /// Pause every torrent in the session.
    pub(crate) async fn pause_torrents(&self) {
        if let Some(s) = self.torrent.lock().unwrap().as_ref() {
            let handles: Vec<_> = s.with_torrents(|t| t.map(|(_, h)| h.clone()).collect());
            for h in handles {
                let _ = s.pause(&h).await;
            }
        }
    }

    /// Resume every torrent in the session.
    pub(crate) async fn resume_torrents(&self) {
        if let Some(s) = self.torrent.lock().unwrap().as_ref() {
            let handles: Vec<_> = s.with_torrents(|t| t.map(|(_, h)| h.clone()).collect());
            for h in handles {
                let _ = s.unpause(&h).await;
            }
        }
    }

    /// info_hash of a queue item, when it is a torrent.
    fn hash_of(&self, id: Uuid) -> Option<String> {
        self.torrent_ids
            .lock()
            .unwrap()
            .iter()
            .find(|(_, v)| **v == id)
            .map(|(k, _)| k.clone())
    }
}


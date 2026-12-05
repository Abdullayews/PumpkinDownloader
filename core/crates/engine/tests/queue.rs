//! Engine tests: queue persistence, restart recovery (E1b), event basics.

use std::path::Path;

use pumpkin_engine::{Engine, ItemOptions, Source};
use uuid::Uuid;

fn tempdir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn add_http(engine: &Engine, url: &str) -> Uuid {
    engine
.add(Source::Http { url: url.into() }, None, ItemOptions::default())
.unwrap()
}

#[test]
fn restart_restores_running_items_as_paused() {
    let dir = tempdir();
    let db = dir.path().join("q.sqlite3");
    let dl = dir.path().join("dl");

    // Session 1: two items, one stuck in `running` (worker died with the process).
    {
        let engine = Engine::open(&db, dl.clone()).unwrap();
        let a = add_http(&engine, "https://example.com/a.bin");
        let b = add_http(&engine, "https://example.com/b.bin");
        let conn = engine_raw(&engine);
        let _ = conn; // not exposed; state flips below through start-less SQL
        // Simulate a crash mid-download: row `a` left as `running`.
        set_state(&db, a, "running");
        set_state(&db, b, "completed");
    }

    // Session 2 (restart): `running` must become `paused`, others untouched.
    {
        let engine = Engine::open(&db, dl.clone()).unwrap();
        let items = engine.list();
        let by_url: std::collections::HashMap<String, String> = items
.iter()
.map(|it| {
                let url = match &it.source {
                    Source::Http { url } => url.clone(),
                    _ => String::new(),
                };
                (url, it.state.clone())
            })
.collect();
        assert_eq!(by_url.get("https://example.com/a.bin").unwrap(), "paused");
        assert_eq!(by_url.get("https://example.com/b.bin").unwrap(), "completed");
    }
}

/// Direct SQL state setter - emulates a worker that died without cleanup.
fn set_state(db: &Path, id: Uuid, state: &str) {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.execute("UPDATE queue SET state=?1 WHERE id=?2", rusqlite::params![state, id.to_string()]).unwrap();
}

/// The engine keeps its connection private; tests do not need it.
fn engine_raw(_e: &Engine) -> () {}

#[test]
fn add_persists_and_lists() {
    let dir = tempdir();
    let db = dir.path().join("q.sqlite3");
    let engine = Engine::open(&db, dir.path().join("dl")).unwrap();
    let id = add_http(&engine, "https://example.com/x.bin");
    let items = engine.list();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, id);
    assert_eq!(items[0].state, "queued");
    // Reopen: row still there (persistence).
    drop(engine);
    let engine2 = Engine::open(&db, dir.path().join("dl")).unwrap();
    assert_eq!(engine2.list().len(), 1);
}

#[test]
fn history_roundtrip_and_clear() {
    let dir = tempdir();
    let db = dir.path().join("q.sqlite3");
    let dl = dir.path().join("dl");
    let engine = Engine::open(&db, dl).unwrap();
    let id = add_http(&engine, "https://example.com/file.zip");
    assert!(engine.history().is_empty());

    // Simulate a finished item: state + a direct history insert (as `start` would do).
    set_state(&db, id, "completed");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute(
        "INSERT INTO history(url, filename, bytes, state, finished_at) VALUES (?1,?2,?3,?4,?5)",
        rusqlite::params!["https://example.com/file.zip", "file.zip", 2048, "completed", "1700000000"],
    )
    .unwrap();
    let h = engine.history();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].url, "https://example.com/file.zip");
    assert_eq!(h[0].bytes, 2048);
    assert_eq!(h[0].state, "completed");

    engine.clear_history().unwrap();
    assert!(engine.history().is_empty());
}

#[test]
fn migration_adds_fail_reason_column() {
    let dir = tempdir();
    let db = dir.path().join("q.sqlite3");
    let dl = dir.path().join("dl");
    // Session 1 with the OLD schema (no fail_reason).
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE queue (
               id TEXT PRIMARY KEY, source_json TEXT NOT NULL, out_path TEXT NOT NULL,
               opts_json TEXT NOT NULL, state TEXT NOT NULL, bytes_done INTEGER NOT NULL DEFAULT 0,
               total INTEGER, created_at TEXT NOT NULL
             );",
        )
        .unwrap();
    }
    // Session 2: open() must migrate and not panic.
    let engine = Engine::open(&db, dl).unwrap();
    let id = add_http(&engine, "https://example.com/mig.bin");
    let item = engine.get(id).unwrap();
    assert_eq!(item.fail_reason, "");
}

#[test]
fn concurrency_clamp_parks_extra_starts_as_queued() {
    let dir = tempdir();
    let db = dir.path().join("q.sqlite3");
    let dl = dir.path().join("dl");
    let engine = pumpkin_engine::SharedEngine::new(pumpkin_engine::Engine::open(&db, dl).unwrap());

    // Two rows already "running" (simulated), limit 2 -> a third start parks.
    let a = add_http(&engine, "https://example.com/a.bin");
    let b = add_http(&engine, "https://example.com/b.bin");
    let c = add_http(&engine, "https://example.com/c.bin");
    set_state(&db, a, "running");
    set_state(&db, b, "running");
    engine.set_concurrency(2);

    let rt = tokio::runtime::Runtime::new().unwrap();
    let engine2 = engine.clone();
    rt.block_on(async move {
        engine2.start(c, reqwest::Client::new()).await.unwrap();
    });

    let c_state = engine.list().into_iter().find(|it| it.id == c).map(|it| it.state).unwrap();
    assert_eq!(c_state, "queued", "third start must park when limit=2 with 2 running");
}

#[test]
fn peek_next_queued_respects_limit() {
    let dir = tempdir();
    let db = dir.path().join("q.sqlite3");
    let dl = dir.path().join("dl");
    let engine = Engine::open(&db, dl).unwrap();
    let a = add_http(&engine, "https://example.com/a.bin");
    let b = add_http(&engine, "https://example.com/b.bin");

    // Nothing running: the oldest queued item is visible.
    let a_str = a.to_string();
    assert_eq!(engine.peek_next_queued(), Some(a_str));
    set_state(&db, a, "running");
    engine.set_concurrency(1);
    // Saturated: nothing offered.
    assert_eq!(engine.peek_next_queued(), None);
    let _ = b;
}

#[test]
fn part_offsets_math() {
    use pumpkin_http::PartProgress;
    // 3 parts over 3000 bytes: bases = [0,1000,2000].
    let parts = vec![
        PartProgress { index: 0, downloaded: 100, total: 1000 },
        PartProgress { index: 1, downloaded: 200, total: 1000 },
        PartProgress { index: 2, downloaded: 300, total: 1000 },
    ];
    let got = pumpkin_engine::part_offsets(&parts, 3, 3000);
    assert_eq!(got, vec![100, 1200, 2300]);

    // Single part: just its downloaded count.
    let one = vec![PartProgress { index: 0, downloaded: 42, total: 0 }];
    assert_eq!(pumpkin_engine::part_offsets(&one, 1, 0), vec![42]);
}

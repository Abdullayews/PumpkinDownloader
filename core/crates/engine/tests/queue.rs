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

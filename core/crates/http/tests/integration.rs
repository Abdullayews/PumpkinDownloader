//! M1 integration test: segmented download against a local test server
//! Covers range requests, pause/resume, and cancel keeping the partial file.

use std::sync::Arc;
use std::time::Duration;

use pumpkin_http::{Control, DownloadOptions, TaskState};
use tokio::sync::{mpsc, watch};

/// Minimal range-capable HTTP test server (GET/HEAD, Range: bytes=a-b).
/// Each test gets its own instance on a random port.
/// If `throttle_status` is set, the first N range requests answer with that
/// status plus a `Retry-After: 1` header (Retry-After honor testing).
async fn spawn_server(payload: Vec<u8>) -> String {
    spawn_server_with(payload, None).await
}

async fn spawn_server_with(payload: Vec<u8>, throttle_status: Option<(u16, u32)>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let payload = Arc::new(payload);
    let throttled = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let limit = throttle_status.map(|(_, n)| n).unwrap_or(0);
    let status_code = throttle_status.map(|(s, _)| s).unwrap_or(200);
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = match listener.accept().await {
                Ok(x) => x,
                Err(_) => break,
            };
            let payload = payload.clone();
            let throttled = throttled.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                if !req.starts_with("GET") && !req.starts_with("HEAD") {
                    return;
                }
                let total = payload.len();
                // Throttled answers apply to GET with a Range header.
                if limit > 0 && req.to_lowercase().contains("range:") {
                    let nth = throttled.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if nth < limit {
                        let head = format!(
                            "HTTP/1.1 {} Too Many Requests\r\nContent-Length: 0\r\nRetry-After: 1\r\nConnection: close\r\n\r\n",
                            status_code
                        );
                        let _ = sock.write_all(head.as_bytes()).await;
                        let _ = sock.shutdown().await;
                        return;
                    }
                }
                let (start, end) = parse_range(&req, total);
                let partial = req.to_lowercase().contains("range:");
                let body: &[u8] = if partial { &payload[start..=end] } else { &payload[..] };
                let status = if partial { "206 Partial Content" } else { "200 OK" };
                let cr = if partial {
                    format!("Content-Range: bytes {}-{}/{}\r\n", start, end, total)
                } else {
                    String::new()
                };
                let head = format!(
                    "HTTP/1.1 {}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{}Connection: close\r\n\r\n",
                    status,
                    body.len(),
                    cr
                );
                let _ = sock.write_all(head.as_bytes()).await;
                for chunk in body.chunks(512) {
                    if sock.write_all(chunk).await.is_err() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                let _ = sock.shutdown().await;
            });
        }
    });
    addr
}

fn parse_range(req: &str, total: usize) -> (usize, usize) {
    for line in req.lines() {
        if line.to_lowercase().starts_with("range:") {
            let spec = line.split(':').nth(1).unwrap_or("").trim().trim_start_matches("bytes=");
            if let Some((a, b)) = spec.split_once('-') {
                let start: usize = a.trim().parse().unwrap_or(0);
                let end: usize = b
.trim()
.parse()
.unwrap_or(total.saturating_sub(1))
.min(total.saturating_sub(1));
                return (start.min(end), end);
            }
        }
    }
    (0, total.saturating_sub(1))
}

fn pattern(n: usize) -> Vec<u8> {
    (0u8..=255).cycle().take(n).collect()
}

/// Install the ring crypto provider once for the whole test binary
/// (reqwest is built with `rustls-no-provider`).
fn install_crypto() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

#[tokio::test]
async fn segmented_download_reassembles_the_file() {
    install_crypto();
    let payload = pattern(300_000);
    let addr = spawn_server(payload.clone()).await;
    let url = format!("http://{}/file.bin", addr);

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.bin");
    let opts = DownloadOptions {
        url,
        out_path: out.clone(),
        parts: 4,
        max_retries: 50,
..Default::default()
    };
    let (_ctrl_tx, ctrl_rx) = watch::channel(Control::Running);
    let (prog_tx, mut prog_rx) = mpsc::channel(64);
    let client = reqwest::Client::new();
    let task = tokio::spawn(async move { pumpkin_http::download(opts, ctrl_rx, prog_tx, client).await });

    let mut saw_running = false;
    while let Some(s) = prog_rx.recv().await {
        if s.state == TaskState::Running {
            saw_running = true;
        }
    }
    let res = task.await.unwrap().unwrap();
    assert!(saw_running, "must emit Running progress events");
    assert_eq!(res.bytes, 300_000);
    assert_eq!(res.parts_used, 4, "server supports ranges -> 4 parts");
    let got = std::fs::read(&out).unwrap();
    assert_eq!(got.len(), 300_000);
    assert_eq!(got, payload, "no-merge direct-offset writes must reassemble exactly");
}

#[tokio::test]
async fn pause_resume_then_complete() {
    install_crypto();
    let payload = pattern(150_000);
    let addr = spawn_server(payload.clone()).await;
    let url = format!("http://{}/pause.bin", addr);

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("pause.bin");
    let opts = DownloadOptions {
        url,
        out_path: out.clone(),
        parts: 2,
        max_retries: 50,
        speed_limit_bps: Some(30_000),
..Default::default()
    };
    let (ctrl_tx, ctrl_rx) = watch::channel(Control::Running);
    let (prog_tx, mut prog_rx) = mpsc::channel(64);
    let client = reqwest::Client::new();
    let task = tokio::spawn(async move { pumpkin_http::download(opts, ctrl_rx, prog_tx, client).await });

    // Wait for the first progress signal, then pause right away - with the
    // speed limit in place the download keeps running, so the pause is
    // guaranteed to land. Note: the download finishes in 2.5 s here, so the
    // pause is sent repeatedly in a loop.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    while tokio::time::Instant::now() < deadline {
        let _ = ctrl_tx.send(Control::Paused);
        match prog_rx.try_recv() {
            Ok(s) if s.state == TaskState::Paused => break,
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
            _ => {}
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(80)).await;
    ctrl_tx.send(Control::Running).unwrap();

    let mut saw_paused = false;
    while let Some(s) = prog_rx.recv().await {
        if s.state == TaskState::Paused {
            saw_paused = true;
        }
    }
    let res = task.await.unwrap().unwrap();
    assert!(saw_paused, "must emit Paused event");
    assert_eq!(res.bytes, 150_000);
    let got = std::fs::read(&out).unwrap();
    assert_eq!(got, payload, "resume must not corrupt already-written bytes");
}

#[tokio::test]
async fn cancel_keeps_partial_file_for_resume() {
    install_crypto();
    let payload = pattern(900_000);
    let addr = spawn_server(payload.clone()).await;
    let url = format!("http://{}/big.bin", addr);

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("big.bin");
    let opts = DownloadOptions { url, out_path: out.clone(), parts: 4,..Default::default() };
    let (ctrl_tx, ctrl_rx) = watch::channel(Control::Running);
    let (prog_tx, _prog_rx) = mpsc::channel(64);
    let client = reqwest::Client::new();
    let task = tokio::spawn(async move { pumpkin_http::download(opts, ctrl_rx, prog_tx, client).await });
    tokio::time::sleep(Duration::from_millis(150)).await;
    ctrl_tx.send(Control::Cancelled).unwrap();
    let res = task.await.unwrap();
    assert!(res.is_err(), "cancelled download must return Err");
    assert!(out.exists(), "partial file must remain on disk for a later resume");
}

#[tokio::test]
async fn speed_limit_stays_under_the_cap() {
    install_crypto();
    // A6b: with a 200 KB/s cap, 600 KB must take at least ~2 s wall time
    // (allowing scheduling slack, but nowhere near the unlimited run).
    let payload = pattern(600_000);
    let addr = spawn_server(payload.clone()).await;
    let url = format!("http://{}/limited.bin", addr);

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("limited.bin");
    let opts = DownloadOptions {
        url,
        out_path: out.clone(),
        parts: 1,
        speed_limit_bps: Some(200_000),
..Default::default()
    };
    let (_ctrl_tx, ctrl_rx) = watch::channel(Control::Running);
    let (prog_tx, _prog_rx) = mpsc::channel(64);
    let client = reqwest::Client::new();
    let t0 = std::time::Instant::now();
    pumpkin_http::download(opts, ctrl_rx, prog_tx, client).await.unwrap();
    let took = t0.elapsed();
    assert!(
        took >= Duration::from_millis(2_000),
        "600 KB at 200 KB/s must take >= 2s, took {took:?}"
    );
    let got = std::fs::read(&out).unwrap();
    assert_eq!(got, payload);
}

#[tokio::test]
async fn retry_after_header_is_honored() {
    install_crypto();
    // A6: first two range requests get 429 + Retry-After: 1; the downloader
    // must wait that second and still finish correctly.
    let payload = pattern(120_000);
    let addr = spawn_server_with(payload.clone(), Some((429, 2))).await;
    let url = format!("http://{}/throttled.bin", addr);

    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("throttled.bin");
    let opts = DownloadOptions {
        url,
        out_path: out.clone(),
        parts: 2,
        max_retries: 10,
..Default::default()
    };
    let (_ctrl_tx, ctrl_rx) = watch::channel(Control::Running);
    let (prog_tx, _prog_rx) = mpsc::channel(64);
    let client = reqwest::Client::new();
    let t0 = std::time::Instant::now();
    pumpkin_http::download(opts, ctrl_rx, prog_tx, client).await.unwrap();
    let took = t0.elapsed();
    assert!(took >= Duration::from_secs(2), "two Retry-After: 1 waits must take >= 2s, took {took:?}");
    let got = std::fs::read(&out).unwrap();
    assert_eq!(got, payload);
}

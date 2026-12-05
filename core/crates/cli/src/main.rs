//! pumpkin CLI - a harness for the Rust core.
//! Commands map 1:1 onto the engine command contract: add, start, pause,
//! resume, cancel/remove, list, replay.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use pumpkin_engine::{Engine, ItemOptions, Source};
use uuid::Uuid;

#[derive(Parser)]
#[command(name = "pumpkin", version, about = "Pumpkin download manager core (M1 CLI)")]
struct Cli {
    /// Directory for the queue database and downloads.
    #[arg(long, default_value = ".pumpkin")]
    dir: PathBuf,
    /// Maximum number of downloads running at once (engine-level).
    #[arg(long, default_value_t = 3)]
    concurrency: usize,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Enqueue an HTTP(S) download (use `-` as URL to read one URL per line from stdin).
    Add {
        url: String,
        #[arg(short = 'o', long)] out: Option<String>,
        #[arg(long, default_value_t = 4)] parts: u32,
        #[arg(long)] md5: Option<String>,
        #[arg(long)] sha256: Option<String>,
        #[arg(long)] limit_bps: Option<u64>,
    },
    Start { id: Uuid },
    Pause { id: Uuid },
    Resume { id: Uuid },
    Remove { id: Uuid, #[arg(long)] keep_file: bool },
    List,
    Replay,
    /// Import links from a text file (one per line; blank lines and `#` comments skipped).
    Import { file: PathBuf },
    /// Extract the first URL from arbitrary text (for clipboard capture).
    Extract { text: String },
    /// Run one download directly (probe + segmented, with progress bars).
    Get {
        url: String,
        #[arg(short = 'o', long)] out: Option<String>,
        #[arg(long, default_value_t = 4)] parts: u32,
        #[arg(long)] limit_bps: Option<u64>,
    },
}

fn install_crypto() {
    // Install the ring crypto provider manually (rustls-no-provider build).
    let _ = rustls::crypto::ring::default_provider().install_default();
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    install_crypto();
    let cli = Cli::parse();
    std::fs::create_dir_all(&cli.dir)?;
    let db_path = cli.dir.join("queue.sqlite3");
    let dl_dir = cli.dir.join("downloads");
    std::fs::create_dir_all(&dl_dir)?;
    let engine = Engine::open(&db_path, dl_dir)?;
    engine.set_concurrency(cli.concurrency);

    match cli.cmd {
    Cmd::Add { url, out, parts, md5, sha256, limit_bps } => {
        let urls: Vec<String> = if url == "-" {
            use std::io::Read;
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
        } else {
            vec![url]
        };
        for u in urls {
            // Accept pasted prose too: extract the URL if the argument is not one.
            let u = match pumpkin_http::extract_url(&u) {
                Some(x) => x,
                None => u,
            };
                let opts = ItemOptions {
                    parts,
                    expected_md5: md5.clone(),
                    expected_sha256: sha256.clone(),
                    speed_limit_bps: limit_bps,
..Default::default()
                };
                let id = engine.add(Source::Http { url: u }, out.clone(), opts)?;
                println!("{id}");
            }
            Ok(())
        }
        Cmd::Start { id } => {
            engine.start(id, client()).await?;
            Ok(())
        }
        Cmd::Pause { id } => {
            engine.pause(id)?;
            Ok(())
        }
        Cmd::Resume { id } => {
            engine.resume(id)?;
            Ok(())
        }
        Cmd::Remove { id, keep_file } => {
            engine.remove(id, !keep_file)?;
            Ok(())
        }
        Cmd::List => {
            for it in engine.list() {
                println!("{}\t{}\t{}\t{}", it.id, it.state, it.bytes_done, it.out_path.display());
            }
            Ok(())
        }
        Cmd::Replay => {
            for ev in engine.replay() {
                println!("{}", serde_json::to_string(&ev)?);
            }
            Ok(())
        }
        Cmd::Import { file } => {
            let text = std::fs::read_to_string(&file)?;
            let mut n = 0;
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                // Each line may carry a bare URL or prose around it.
                let url = match pumpkin_http::extract_url(line) {
                    Some(u) => u,
                    None => {
                        eprintln!("skip (no URL): {line}");
                        continue;
                    }
                };
                let opts = ItemOptions::default();
                let id = engine.add(Source::Http { url }, None, opts)?;
                println!("{id}");
                n += 1;
            }
            println!("imported {n}");
            Ok(())
        }
        Cmd::Extract { text } => {
            match pumpkin_http::extract_url(&text) {
                Some(url) => {
                    println!("{url}");
                    Ok(())
                }
                None => {
                    eprintln!("no URL found");
                    std::process::exit(1);
                }
            }
        }
        Cmd::Get { url, out, parts, limit_bps } => {
            // Direct run with a progress bar (engine path is used by the app).
            let filename = out.unwrap_or_else(|| default_name(&url));
            let opts = pumpkin_http::DownloadOptions {
                url: url.clone(),
                out_path: std::path::Path::new(&filename).to_path_buf(),
                parts,
                speed_limit_bps: limit_bps,
..Default::default()
            };
            let (ctrl_tx, ctrl_rx) = tokio::sync::watch::channel(pumpkin_http::Control::Running);
            let (prog_tx, mut prog_rx): (_, tokio::sync::mpsc::Receiver<pumpkin_http::ProgressSnapshot>) = tokio::sync::mpsc::channel(64);
            let bar = std::sync::Arc::new(indicatif::ProgressBar::new(100));
            bar.set_style(
                indicatif::ProgressStyle::with_template("[{bar:40}] {bytes}/{total_bytes} {bytes_per_sec} eta {eta}")?
            );
            let fwd_bar = bar.clone();
            let fwd = tokio::spawn(async move {
                while let Some(s) = prog_rx.recv().await {
                    if let Some(total) = s.total {
                        fwd_bar.set_length(total);
                    }
                    fwd_bar.set_position(s.downloaded);
                }
            });
            let handle = tokio::spawn(async move {
                pumpkin_http::download(opts, ctrl_rx, prog_tx, client()).await
            });
            // Ctrl-C pauses politely; a second one cancels.
            tokio::select! {
                r = handle => {
                    fwd.await;
                    match r?? {
                        o => { bar.finish_with_message("done"); println!("{}", o.final_path.display()); }
                    }
                }
                _ = tokio::signal::ctrl_c() => {
                    let _ = ctrl_tx.send(pumpkin_http::Control::Cancelled);
                    fwd.await;
                    println!("cancelled (partial file kept for resume)");
                }
            }
            Ok(())
        }
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
.user_agent(pumpkin_http::USER_AGENT)
.build()
.unwrap()
}

fn default_name(url: &str) -> String {
    url.rsplit('/').next().and_then(|s| s.split('?').next()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| "download.bin".into())
}

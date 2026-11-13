//! Process entry: commands, environment, and the Unix socket.
//!
//! The socket lives at `$SPECDEV_HOME/specdev-server.sock` (default
//! `~/.specdev/`), or `SPECDEV_SERVER_SOCKET`. A missing parent directory is
//! created with mode 0700 and the socket gets 0600, so only this user can
//! connect. A live socket at start means another server runs; a dead one is
//! removed. Graceful shutdown removes the socket it created.

use std::error::Error;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::decide::DecideDevice;
use crate::store::Store;
use crate::worker::{Config, Inference};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// `sockaddr_un.sun_path` holds 104 bytes on macOS (108 on Linux),
/// including the trailing NUL.
const MAX_SOCKET_PATH: usize = 103;

const HELP: &str = "\
specdev-server [serve|prepare|--version]

serve (default): serve the v1 API over the user-only Unix socket
prepare: download the TinyJev model into the Hugging Face cache

Clients: the specdev CLI (`specdev service start|stop|status`, `specdev stats`,
`specdev decide`).

Environment:
  SPECDEV_HOME                   moves ~/.specdev (socket and trust file)
  SPECDEV_SERVER_SOCKET          socket path (default $SPECDEV_HOME/specdev-server.sock)
  SPECDEV_SERVER_DEVICE          cpu or metal (default: metal on Apple Silicon, else cpu)
  SPECDEV_SERVER_PRELOAD         1 (default) loads the model at startup; 0 on first decide
  SPECDEV_SERVER_QUEUE_CAPACITY  waiting decide requests, default 8 (1..1024)
  SPECDEV_SERVER_TIMEOUT_SECONDS decide deadline, default 30 (1..3600)
  SPECDEV_SERVER_LOG             stderr log filter, default info
  SPECDEV_CALL_LOG               0 turns off the call log ($SPECDEV_HOME/logs/calls-YYYY-MM.jsonl)
  HF_HOME                        Hugging Face cache";

pub async fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() > 1 {
        return Err("expected a single command; use --help".into());
    }
    match args.first().map(String::as_str) {
        Some("--help" | "-h") => println!("{HELP}"),
        Some("--version" | "-V") => {
            println!("specdev-server {}", env!("CARGO_PKG_VERSION"));
        }
        Some("prepare") => {
            init_logging()?;
            prepare()?;
        }
        None | Some("serve") => {
            init_logging()?;
            serve().await?;
        }
        Some(_) => return Err("unknown command; use --help".into()),
    }
    Ok(())
}

/// Metal is compiled in on Apple Silicon (a target-specific dependency
/// feature) and is the default there; everything else defaults to the CPU.
const DEFAULT_DEVICE: DecideDevice =
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        DecideDevice::Metal
    } else {
        DecideDevice::Cpu
    };

fn device() -> Result<DecideDevice> {
    match std::env::var("SPECDEV_SERVER_DEVICE").as_deref() {
        Ok("metal") => Ok(DecideDevice::Metal),
        Ok("cpu") => Ok(DecideDevice::Cpu),
        Err(_) => Ok(DEFAULT_DEVICE),
        _ => Err("SPECDEV_SERVER_DEVICE must be cpu or metal".into()),
    }
}

fn env_number(
    name: &str,
    default: u64,
    range: std::ops::RangeInclusive<u64>,
) -> Result<u64> {
    let value = match std::env::var(name) {
        Ok(text) => text
            .parse::<u64>()
            .map_err(|_| format!("{name} must be a number"))?,
        Err(_) => default,
    };
    if !range.contains(&value) {
        return Err(
            format!("{name} must be {}..{}", range.start(), range.end()).into()
        );
    }
    Ok(value)
}

fn prepare() -> Result<()> {
    let repo = hf_hub::api::sync::ApiBuilder::from_env()
        .build()?
        .model("AnkitAI/TinyJev-0.6B".into());
    for name in [
        "tinyjev.json",
        "tokenizer.json",
        "config.json",
        "model.safetensors",
        "head.safetensors",
    ] {
        tracing::info!(file = name, "fetching (cached files are reused)");
        let path = repo.get(name)?;
        tracing::info!(path = %path.display(), "ready");
    }
    Ok(())
}

/// Logs go to stderr. `SPECDEV_SERVER_LOG` takes a level or a
/// `target=level` list. `RUST_LOG` is ignored on purpose, so a shell-wide
/// setting doesn't flood the service log with dependency chatter.
fn init_logging() -> Result<()> {
    use std::io::IsTerminal;
    use tracing_subscriber::prelude::*;
    let spec =
        std::env::var("SPECDEV_SERVER_LOG").unwrap_or_else(|_| "info".into());
    let filter: tracing_subscriber::filter::Targets = spec
        .parse()
        .map_err(|error| format!("SPECDEV_SERVER_LOG: {error}"))?;
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_ansi(std::io::stderr().is_terminal()),
        )
        .with(filter)
        .init();
    Ok(())
}

async fn serve() -> Result<()> {
    let device = device()?;
    let capacity =
        env_number("SPECDEV_SERVER_QUEUE_CAPACITY", 8, 1..=1024)? as usize;
    let timeout = env_number("SPECDEV_SERVER_TIMEOUT_SECONDS", 30, 1..=3600)?;
    let preload = match std::env::var("SPECDEV_SERVER_PRELOAD").as_deref() {
        Ok("1") | Err(_) => true,
        Ok("0") => false,
        _ => return Err("SPECDEV_SERVER_PRELOAD must be 0 or 1".into()),
    };
    let path = specdev_api::paths::socket_path();
    let bound = bind(&path)?;
    let (inference, worker) = Inference::spawn(Config {
        device,
        capacity,
        deadline: Duration::from_secs(timeout),
        preload,
    });
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        device = crate::worker::device_name(device),
        preload,
        queue = capacity,
        timeout_s = timeout,
        socket = %path.display(),
        "listening"
    );
    // The router owns the only `Inference` handle. It drops when `serve`
    // returns, which closes the queue and lets the worker thread exit.
    let shutdown = std::sync::Arc::new(tokio::sync::Notify::new());
    let app = crate::http::App {
        inference,
        store: Store::default(),
        shutdown: shutdown.clone(),
    };
    let Bound {
        listener,
        inode,
        _lock: lock,
    } = bound;
    let served = axum::serve(listener, crate::http::router(app))
        .with_graceful_shutdown(shutdown_signal(shutdown))
        .await;
    remove_own_socket(&path, inode);
    // Released only after the socket is gone, so a new server never
    // races the old one's cleanup.
    drop(lock);
    served?;
    worker.join().map_err(|_| "inference worker panicked")?;
    Ok(())
}

/// Ctrl-C, SIGTERM, or `POST /v1/shutdown` (which notifies `requested`).
async fn shutdown_signal(requested: std::sync::Arc<tokio::sync::Notify>) {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate =
        signal(SignalKind::terminate()).expect("install SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {},
        _ = terminate.recv() => {},
        _ = requested.notified() => {},
    }
    tracing::info!("shutting down");
}

/// Take the instance lock and bind the socket, replacing a stale one.
fn bind(path: &Path) -> Result<Bound> {
    if path.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(format!(
            "socket path is longer than {MAX_SOCKET_PATH} bytes: {}; set SPECDEV_SERVER_SOCKET to a shorter path",
            path.display()
        )
        .into());
    }
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
        && !dir.exists()
    {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    // The lock makes "is a server running?" atomic: two servers started at
    // once can't both see a stale socket and both replace it. The kernel
    // drops the lock when the process exits; the file itself stays.
    let lock_path = path.with_extension("lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|error| format!("opening {}: {error}", lock_path.display()))?;
    if let Err(error) = lock.try_lock() {
        return Err(match error {
            std::fs::TryLockError::WouldBlock => {
                format!("specdev-server is already running on {}", path.display())
                    .into()
            }
            std::fs::TryLockError::Error(error) => {
                format!("locking {}: {error}", lock_path.display()).into()
            }
        });
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_socket() => {
            return Err(format!(
                "{} exists and is not a socket; remove it or set SPECDEV_SERVER_SOCKET",
                path.display()
            )
            .into());
        }
        Ok(_) => {
            if std::os::unix::net::UnixStream::connect(path).is_ok() {
                return Err(format!(
                    "specdev-server is already running on {}",
                    path.display()
                )
                .into());
            }
            std::fs::remove_file(path)?;
            tracing::info!(socket = %path.display(), "removed stale socket");
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let listener = tokio::net::UnixListener::bind(path)
        .map_err(|error| format!("binding {}: {error}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let inode = std::fs::symlink_metadata(path)?.ino();
    Ok(Bound {
        listener,
        inode,
        _lock: lock,
    })
}

/// The listening socket plus what shutdown needs: the socket's inode, so
/// only our own file is removed, and the instance lock, held until exit.
struct Bound {
    listener: tokio::net::UnixListener,
    inode: u64,
    _lock: std::fs::File,
}

fn remove_own_socket(path: &PathBuf, inode: u64) {
    if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.ino() == inode) {
        let _ = std::fs::remove_file(path);
    }
}

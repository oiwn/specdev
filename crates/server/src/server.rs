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
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::database::Database;
use crate::decide::{Decider, MODEL, OpenRouter};
use crate::events::{Reader, SurrealEvents};
use crate::mail::SurrealMail;
use crate::store::Store;
use crate::task::SurrealTasks;
use crate::worker::{Config, Inference};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// `sockaddr_un.sun_path` holds 104 bytes on macOS (108 on Linux),
/// including the trailing NUL.
const MAX_SOCKET_PATH: usize = 103;

const HELP: &str = "\
specdev-server [serve|--version]

serve (default): serve the API over the user-only Unix socket

Clients: the specdev CLI (`specdev service start|stop|restart|status`, `specdev stats`,
`specdev decide`, `specdev msg`, `specdev events`).

Environment:
  OPENROUTER_API_KEY             hosted Jev key; .env in the working directory or ~/.specdev is loaded
  SURREALDB_*                    remote task store; see docs/server.md
  SPECDEV_HOME                   moves ~/.specdev (socket and trust file)
  SPECDEV_SERVER_SOCKET          socket path (default $SPECDEV_HOME/specdev-server.sock)
  SPECDEV_SERVER_QUEUE_CAPACITY  waiting decide requests, default 8 (1..1024)
  SPECDEV_SERVER_TIMEOUT_SECONDS decide deadline, default 30 (1..3600)
  SPECDEV_SERVER_LOG             stderr log filter, default info
  SPECDEV_CALL_LOG               0 turns off the call log ($SPECDEV_HOME/logs/calls-YYYY-MM.jsonl)
";

/// The line for the embedded store, which only a build with it has.
#[cfg(feature = "embedded")]
const EMBEDDED_HELP: &str = "  SPECDEV_DB_PATH                embedded task store directory (default $SPECDEV_HOME/db); off for no store\n";

#[cfg(not(feature = "embedded"))]
const EMBEDDED_HELP: &str = "";

pub async fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() > 1 {
        return Err("expected a single command; use --help".into());
    }
    match args.first().map(String::as_str) {
        Some("--help" | "-h") => print!("{HELP}{EMBEDDED_HELP}"),
        Some("--version" | "-V") => {
            println!("specdev-server {}", env!("CARGO_PKG_VERSION"));
        }
        None | Some("serve") => {
            init_logging()?;
            serve().await?;
        }
        Some(_) => return Err("unknown command; use --help".into()),
    }
    Ok(())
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

/// Load `.env` from the server's working directory, then from
/// `~/.specdev/.env` (`SPECDEV_HOME` moves it). The working directory wins
/// because dotenvy never overwrites an existing variable; variables already
/// in the environment win over both files. Absent files are fine.
fn load_dotenv() {
    load_dotenv_file(Path::new(".env"));
    load_dotenv_file(&specdev_api::paths::home().join(".env"));
}

fn load_dotenv_file(path: &Path) {
    match dotenvy::from_path(path) {
        Ok(()) => tracing::info!(path = %path.display(), "loaded .env"),
        Err(error) if error.not_found() => {}
        Err(_) => {
            tracing::warn!(path = %path.display(), "could not read .env")
        }
    }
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
    let started = Instant::now();
    let capacity =
        env_number("SPECDEV_SERVER_QUEUE_CAPACITY", 8, 1..=1024)? as usize;
    let timeout = env_number("SPECDEV_SERVER_TIMEOUT_SECONDS", 30, 1..=3600)?;
    let deadline = Duration::from_secs(timeout);
    let path = specdev_api::paths::socket_path();
    let bound = bind(&path)?;
    load_dotenv();
    let decider: Option<Arc<dyn Decider>> = OpenRouter::from_env(deadline)
        .map(|decider| Arc::new(decider) as Arc<dyn Decider>);
    let configured = decider.is_some();
    let database = Database::from_env();
    let store_configured = database.configured();
    // The embedded store opens before anything is served. A directory that
    // another process holds, or one that cannot be read, stops the server
    // here with its reason instead of failing every store route later.
    #[cfg(feature = "embedded")]
    if let Err(error) = database.open().await {
        remove_own_socket(&path, bound.inode);
        // The instance lock goes last, once our socket is gone.
        drop(bound);
        return Err(error.into());
    }
    if configured {
        tracing::info!(model = MODEL, "decider configured");
    } else {
        tracing::warn!(
            "decider unconfigured: set OPENROUTER_API_KEY in .env or the environment; decide returns decider_unconfigured"
        );
    }
    let (inference, worker) = Inference::spawn(Config {
        capacity,
        deadline,
        decider,
    });
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        decider = configured,
        store = store_configured,
        model = MODEL,
        queue = capacity,
        timeout_s = timeout,
        socket = %path.display(),
        "listening"
    );
    // The router owns the only `Inference` handle. It drops when `serve`
    // returns, which closes the queue and lets the worker thread exit.
    let shutdown = std::sync::Arc::new(tokio::sync::Notify::new());
    // The JSONL logs are the source of the event table; the reader loads
    // their new lines in the background and never holds up a request.
    let events = std::sync::Arc::new(Reader::new(
        std::sync::Arc::new(SurrealEvents::new(database.clone())),
        specdev_api::paths::home().join("logs"),
    ));
    let reader = tokio::spawn(events.clone().run());
    let app = crate::http::App {
        inference,
        store: Store::default(),
        database: database.clone(),
        mail: Arc::new(SurrealMail::new(database.clone())),
        projects: Arc::new(crate::project::SurrealProjects::new(database.clone())),
        tasks: Arc::new(SurrealTasks::new(database)),
        ensured_projects: Arc::new(tokio::sync::Mutex::new(
            std::collections::HashSet::new(),
        )),
        events,
        started,
        exe: crate::http::Binary::current(),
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
    // Stopped once nothing is served: a load cut short commits nothing.
    reader.abort();
    remove_own_socket(&path, inode);
    // Released only after the socket is gone, so a new server never
    // races the old one's cleanup.
    drop(lock);
    served?;
    worker.join().map_err(|_| "decision worker panicked")?;
    Ok(())
}

/// Ctrl-C, SIGTERM, or `POST /shutdown` (which notifies `requested`).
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

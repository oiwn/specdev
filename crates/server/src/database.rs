//! The task store: a remote SurrealDB, or the embedded SurrealKV engine on
//! disk (`embedded` builds, when `SURREALDB_HOST` is unset). The server owns
//! the credentials; the CLI only sees health.
//!
//! The remote store connects lazily. A failed connection or probe drops the
//! client so the next request retries. The embedded store is different: it
//! opens once, before the socket is served, with the schema applied
//! (`Database::open`), and is never dropped, since SurrealKV locks its
//! directory until its engine has wound down and a reopen would fail on this
//! process's own lock.

use std::future::Future;
use std::path::Path;
#[cfg(feature = "embedded")]
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(feature = "embedded")]
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use specdev_api::routes::{StoreAuthLevel, StoreHealth, StoreIdentity};
use surrealdb::Surreal;
use surrealdb::engine::any::{Any, connect};
use surrealdb::opt::auth::{Database as DatabaseAuth, Namespace, Root};
use surrealdb::types::{NotFoundError, QueryError};
use tokio::sync::{Mutex, Semaphore};

/// The schema files, exactly as `surrealkit sync` applies them to a remote
/// store. The server applies them itself only to the embedded store it
/// owns; the tests apply them to their in-memory engines.
#[cfg(any(test, feature = "embedded"))]
pub(crate) const PROJECT_SCHEMA: &str =
    include_str!("../../../database/schema/project.surql");
#[cfg(any(test, feature = "embedded"))]
pub(crate) const TASK_SCHEMA: &str =
    include_str!("../../../database/schema/task.surql");
#[cfg(any(test, feature = "embedded"))]
pub(crate) const MAIL_SCHEMA: &str =
    include_str!("../../../database/schema/mail.surql");
#[cfg(any(test, feature = "embedded"))]
pub(crate) const EVENT_SCHEMA: &str =
    include_str!("../../../database/schema/event.surql");

/// Every schema file, applied when the embedded store opens. The remote
/// store keeps `surrealkit sync`; the server changes no schema but its own.
/// Task before mail: a thread's task field names the task table.
#[cfg(feature = "embedded")]
static EMBEDDED_SCHEMA: LazyLock<String> = LazyLock::new(|| {
    format!("{PROJECT_SCHEMA}\n{TASK_SCHEMA}\n{MAIL_SCHEMA}\n{EVENT_SCHEMA}")
});

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const STORE_ATTEMPTS: usize = 5;
const STORE_BACKOFF: [Duration; 4] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
];

/// Why [`Database::client`] handed out no client. The settings carry no
/// secret, so an invalid one is named; connection errors are redacted.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientError {
    Unconfigured,
    Message(String),
}

/// A store operation's connection failure, store failure, or domain refusal.
/// Only a store failure classified as transient is retried.
#[derive(Debug)]
pub enum WriteError<E> {
    Client(ClientError),
    Store(surrealdb::Error),
    Refused(E),
}

impl<E> From<E> for WriteError<E> {
    fn from(error: E) -> Self {
        Self::Refused(error)
    }
}

#[derive(Clone)]
pub struct Database {
    configuration: Configuration,
    client: Arc<Mutex<Option<Surreal<Any>>>>,
    /// One permit covers a complete write, including retries and rollback.
    /// Plain reads do not take it.
    writes: Arc<Semaphore>,
}

#[derive(Clone)]
enum Configuration {
    Missing,
    Invalid(String),
    Ready(Settings),
}

#[derive(Clone, PartialEq)]
struct Settings {
    host: String,
    namespace: String,
    database: String,
    username: String,
    password: String,
    auth_level: AuthLevel,
    /// The directory of the embedded store; `None` for a remote one.
    #[cfg(feature = "embedded")]
    embedded: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AuthLevel {
    Root,
    Namespace,
    Database,
}

/// Why the embedded store could not be opened at startup. The server
/// refuses to start rather than serve without its own store.
#[cfg(feature = "embedded")]
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(
        "the embedded store at {} is already open in another process; stop that server, or set SPECDEV_DB_PATH to another directory",
        .0.display()
    )]
    Locked(PathBuf),
    #[error(
        "the embedded store at {} did not open within {} s",
        .0.display(),
        PROBE_TIMEOUT.as_secs()
    )]
    TimedOut(PathBuf),
    #[error("the embedded store at {} could not be opened: {}", .0.display(), .1)]
    Failed(PathBuf, String),
}

#[cfg(feature = "embedded")]
impl OpenError {
    /// The failure of opening `path`, naming the one condition a second
    /// server on the same directory can act on.
    fn open(path: PathBuf, error: &surrealdb::Error) -> Self {
        let locked = error_chain(error).any(|error| {
            error
                .to_string()
                .contains("already locked by another process")
        });
        if locked {
            Self::Locked(path)
        } else {
            Self::Failed(path, error.to_string())
        }
    }
}

impl Database {
    pub fn from_env() -> Self {
        let configuration = match Settings::from_env() {
            Ok(Some(settings)) => Configuration::Ready(settings),
            Ok(None) => Self::default_store(),
            Err(message) => Configuration::Invalid(message),
        };
        Self {
            configuration,
            client: Arc::new(Mutex::new(None)),
            writes: Arc::new(Semaphore::new(1)),
        }
    }

    /// The store no remote settings name: the embedded one where this build
    /// has it, and none otherwise.
    #[cfg(not(feature = "embedded"))]
    fn default_store() -> Configuration {
        Configuration::Missing
    }

    #[cfg(feature = "embedded")]
    fn default_store() -> Configuration {
        match Settings::embedded_from_env() {
            Ok(Some(settings)) => Configuration::Ready(settings),
            Ok(None) => Configuration::Missing,
            Err(message) => Configuration::Invalid(message),
        }
    }

    /// Open the embedded store now and keep it for this process: connect,
    /// apply the schema, and cache the client. A remote, absent, or invalid
    /// store is left alone. Runs on a worker thread, whose stack the embedded
    /// engine needs (see `main`). Calling it again is harmless.
    #[cfg(feature = "embedded")]
    pub async fn open(&self) -> Result<(), OpenError> {
        let settings = match &self.configuration {
            Configuration::Ready(settings) if settings.embedded.is_some() => {
                settings.clone()
            }
            _ => return Ok(()),
        };
        let path = settings
            .embedded
            .clone()
            .expect("an embedded configuration carries its path");
        let mut cached = self.client.lock().await;
        if cached.is_some() {
            return Ok(());
        }
        let opening = tokio::spawn(async move { connect_to(&settings).await });
        let db = match tokio::time::timeout(PROBE_TIMEOUT, opening).await {
            Ok(Ok(Ok(db))) => db,
            Ok(Ok(Err(error))) => return Err(OpenError::open(path, &error)),
            Ok(Err(error)) => {
                return Err(OpenError::Failed(
                    path,
                    format!("the opening task failed: {error}"),
                ));
            }
            Err(_) => return Err(OpenError::TimedOut(path)),
        };
        *cached = Some(db);
        Ok(())
    }

    /// A lazy database facade over an already connected in-memory client.
    /// Route and transfer scenarios use the real repositories and this same
    /// retrying path without touching a configured remote store.
    #[cfg(test)]
    pub(crate) fn memory(client: Surreal<Any>) -> Self {
        Self {
            configuration: Configuration::Ready(Settings {
                host: "mem://".into(),
                namespace: "specdev".into(),
                database: "test".into(),
                username: String::new(),
                password: String::new(),
                auth_level: AuthLevel::Root,
                #[cfg(feature = "embedded")]
                embedded: None,
            }),
            client: Arc::new(Mutex::new(Some(client))),
            writes: Arc::new(Semaphore::new(1)),
        }
    }

    /// No store settings, whatever the environment holds: for tests of
    /// what a route says without a store.
    #[cfg(test)]
    pub(crate) fn unconfigured() -> Self {
        Self {
            configuration: Configuration::Missing,
            client: Arc::new(Mutex::new(None)),
            writes: Arc::new(Semaphore::new(1)),
        }
    }

    pub fn configured(&self) -> bool {
        matches!(self.configuration, Configuration::Ready(_))
    }

    /// The store's non-secret identity, without a connection or probe.
    pub fn identity(&self) -> Option<StoreIdentity> {
        match &self.configuration {
            Configuration::Ready(settings) => Some(settings.identity()),
            Configuration::Missing | Configuration::Invalid(_) => None,
        }
    }

    /// The connected client for store operations, connecting on first use.
    /// A failed connection is an error with credentials redacted; nothing
    /// is cached, so the next call retries. Call [`Self::disconnect`] when
    /// an operation fails, so a stale session is dropped too.
    pub async fn client(&self) -> Result<Surreal<Any>, ClientError> {
        let settings = match &self.configuration {
            Configuration::Missing => return Err(ClientError::Unconfigured),
            Configuration::Invalid(message) => {
                return Err(ClientError::Message(message.clone()));
            }
            Configuration::Ready(settings) => settings,
        };
        let mut cached = self.client.lock().await;
        if let Some(db) = cached.as_ref() {
            return Ok(db.clone());
        }
        match tokio::time::timeout(PROBE_TIMEOUT, connect_to(settings)).await {
            Ok(Ok(db)) => {
                *cached = Some(db.clone());
                Ok(db)
            }
            Ok(Err(error)) => Err(ClientError::Message(redact_error(
                &error.to_string(),
                settings,
            ))),
            Err(_) => Err(ClientError::Message(format!(
                "database did not answer within {} s",
                PROBE_TIMEOUT.as_secs()
            ))),
        }
    }

    /// Run one whole store write at a time on the shared client. Every retry
    /// calls `operation` again, so its transaction, timestamp, and generated
    /// ids are all drawn afresh. Reads stay concurrent.
    pub async fn write<T, E, F, Fut>(
        &self,
        mut operation: F,
    ) -> Result<T, WriteError<E>>
    where
        F: FnMut(Surreal<Any>) -> Fut + Send,
        Fut: Future<Output = Result<T, WriteError<E>>> + Send,
        T: Send,
        E: Send,
    {
        let _permit = self
            .writes
            .acquire()
            .await
            .expect("the database write gate is never closed");
        let db = self.client().await.map_err(WriteError::Client)?;
        let result = retry_store(&mut operation, db, "write").await;
        if matches!(result, Err(WriteError::Store(_))) {
            self.disconnect().await;
        }
        result
    }

    /// Run one whole store read on the shared client. Every retry calls
    /// `operation` again, so a multi-query read starts over. Reads do not take
    /// the write permit and may run alongside writes and each other.
    pub async fn read<T, E, F, Fut>(
        &self,
        mut operation: F,
    ) -> Result<T, WriteError<E>>
    where
        F: FnMut(Surreal<Any>) -> Fut + Send,
        Fut: Future<Output = Result<T, WriteError<E>>> + Send,
        T: Send,
        E: Send,
    {
        let db = self.client().await.map_err(WriteError::Client)?;
        let result = retry_store(&mut operation, db, "read").await;
        if matches!(result, Err(WriteError::Store(_))) {
            self.disconnect().await;
        }
        result
    }

    /// The same gated retry loop for a repository on an already connected
    /// test client. Production repositories share their [`Self`] instead.
    #[cfg(test)]
    pub(crate) async fn write_on<T, E, F, Fut>(
        gate: &Semaphore,
        client: &Surreal<Any>,
        mut operation: F,
    ) -> Result<T, WriteError<E>>
    where
        F: FnMut(Surreal<Any>) -> Fut + Send,
        Fut: Future<Output = Result<T, WriteError<E>>> + Send,
        T: Send,
        E: Send,
    {
        let _permit = gate
            .acquire()
            .await
            .expect("the database write gate is never closed");
        retry_store(&mut operation, client.clone(), "write").await
    }

    /// The same ungated retry loop for a repository on an already connected
    /// test client.
    #[cfg(test)]
    pub(crate) async fn read_on<T, E, F, Fut>(
        client: &Surreal<Any>,
        mut operation: F,
    ) -> Result<T, WriteError<E>>
    where
        F: FnMut(Surreal<Any>) -> Fut + Send,
        Fut: Future<Output = Result<T, WriteError<E>>> + Send,
        T: Send,
        E: Send,
    {
        retry_store(&mut operation, client.clone(), "read").await
    }

    /// Drop the cached client; the next operation reconnects. Never the
    /// embedded store: SurrealKV keeps its directory locked until its engine
    /// has wound down, which a dropped client does only on a background
    /// task, so a reopen at once fails on this process's own lock and every
    /// later operation with it. A store error there is a failed operation,
    /// not a dead connection.
    pub async fn disconnect(&self) {
        let mut cached = self.client.lock().await;
        if let Configuration::Ready(settings) = &self.configuration {
            forget(&mut cached, settings);
        }
    }

    /// A database for the cloud tests, which run only when `SURREALDB_HOST`
    /// is set. Root signs in to a throwaway namespace and database of their
    /// own (the namespace is returned, for the test to remove); scoped users
    /// keep their configured test namespace and database.
    #[cfg(test)]
    pub(crate) fn throwaway(database: &str) -> Option<(Self, Option<String>)> {
        let mut settings =
            Settings::from_env().expect("read SURREALDB_* settings")?;
        let namespace = (settings.auth_level == AuthLevel::Root).then(|| {
            settings.namespace = format!("specdev_test_{}", std::process::id());
            settings.database = database.into();
            settings.namespace.clone()
        });
        Some((
            Self {
                configuration: Configuration::Ready(settings),
                client: Arc::new(Mutex::new(None)),
                writes: Arc::new(Semaphore::new(1)),
            },
            namespace,
        ))
    }

    /// Connect on first use, then probe the cached client. Any failure
    /// clears it, including a stale authenticated session.
    pub async fn health(&self) -> StoreHealth {
        let settings = match &self.configuration {
            Configuration::Missing => return StoreHealth::Unconfigured,
            Configuration::Invalid(message) => {
                return StoreHealth::Error {
                    message: message.clone(),
                };
            }
            Configuration::Ready(settings) => settings,
        };
        let mut cached = self.client.lock().await;
        let probe = tokio::time::timeout(PROBE_TIMEOUT, async {
            let db = match cached.as_ref() {
                Some(db) => db.clone(),
                None => {
                    let db = connect_to(settings).await?;
                    *cached = Some(db.clone());
                    db
                }
            };
            let started = Instant::now();
            db.health().await?;
            let version = db.version().await?;
            Ok::<_, surrealdb::Error>((
                version.to_string(),
                started.elapsed().as_secs_f64() * 1000.0,
            ))
        })
        .await;

        match probe {
            Ok(Ok((version, round_trip_ms))) => {
                let identity = settings.identity();
                StoreHealth::Connected {
                    endpoint: identity.endpoint,
                    namespace: identity.namespace,
                    database: identity.database,
                    auth_level: identity.auth_level,
                    version,
                    round_trip_ms,
                }
            }
            Ok(Err(error)) => {
                forget(&mut cached, settings);
                StoreHealth::Error {
                    message: redact_error(&error.to_string(), settings),
                }
            }
            Err(_) => {
                forget(&mut cached, settings);
                StoreHealth::Error {
                    message: format!(
                        "database did not answer within {} s",
                        PROBE_TIMEOUT.as_secs()
                    ),
                }
            }
        }
    }
}

/// Clear a cached client that failed, unless the store must stay open.
fn forget(cached: &mut Option<Surreal<Any>>, settings: &Settings) {
    if settings.embedded_path().is_none() {
        *cached = None;
    }
}

/// Retry only transient store failures, never a domain refusal. Writes hold
/// their permit for this whole loop; reads run it without the permit.
async fn retry_store<T, E, C, F, Fut>(
    operation: &mut F,
    context: C,
    operation_kind: &'static str,
) -> Result<T, WriteError<E>>
where
    C: Clone + Send,
    F: FnMut(C) -> Fut + Send,
    Fut: Future<Output = Result<T, WriteError<E>>> + Send,
    T: Send,
    E: Send,
{
    for attempt in 1..=STORE_ATTEMPTS {
        match operation(context.clone()).await {
            Ok(value) => return Ok(value),
            Err(WriteError::Store(error)) if is_retryable(&error) => {
                let reason = retry_reason(&error);
                if attempt == STORE_ATTEMPTS {
                    tracing::warn!(
                        attempts = attempt,
                        operation = operation_kind,
                        kind = error.details().kind_str(),
                        reason,
                        "store operation failed after retries"
                    );
                    return Err(WriteError::Store(error));
                }
                let backoff = STORE_BACKOFF[attempt - 1];
                let delay = backoff
                    + Duration::from_millis(jitter_ms(backoff.as_millis() as u64));
                tracing::debug!(
                    attempt,
                    next_attempt = attempt + 1,
                    backoff_ms = delay.as_millis(),
                    operation = operation_kind,
                    kind = error.details().kind_str(),
                    reason,
                    "retrying store operation"
                );
                tokio::time::sleep(delay).await;
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("the retry loop returns on its last attempt")
}

/// SurrealDB 4 exposes transaction conflicts and missing transactions as
/// structured errors. Cloud resource failures still arrive as messages, so
/// keep a narrow message fallback for those known transient replies.
fn is_retryable(error: &surrealdb::Error) -> bool {
    // A failed ASSERT is a domain refusal even when its text happens to
    // mention a transaction. Otherwise known transient replies win over the
    // broad validation/thrown categories: SurrealDB has reported missing
    // transactions through both, and the mail write must still retry them.
    if error_chain(error)
        .any(|error| error.to_string().to_ascii_lowercase().contains("assert"))
    {
        return false;
    }
    retry_reason(error).is_some()
}

fn retry_reason(error: &surrealdb::Error) -> Option<&'static str> {
    error_chain(error).find_map(|error| {
        if matches!(error.query_details(), Some(QueryError::TransactionConflict)) {
            return Some("transaction_conflict");
        }
        if matches!(error.not_found_details(), Some(NotFoundError::Transaction)) {
            return Some("transaction_not_found");
        }
        let message = error.to_string().to_ascii_lowercase();
        [
            ("isolate_memory", "isolate_memory"),
            ("transaction not found", "transaction_not_found"),
            ("transaction conflict", "transaction_conflict"),
            ("can be retried", "can_be_retried"),
            ("overloaded", "overloaded"),
        ]
        .into_iter()
        .find_map(|(needle, reason)| message.contains(needle).then_some(reason))
    })
}

fn error_chain(
    error: &surrealdb::Error,
) -> impl Iterator<Item = &surrealdb::Error> {
    std::iter::successors(Some(error), |error| error.cause())
}

/// A small deterministic-per-process mixer avoids a random dependency. The
/// added jitter is between zero and the attempt's base backoff.
fn jitter_ms(span: u64) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut value = NEXT
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            Some(value.wrapping_add(0x9e3779b97f4a7c15))
        })
        .unwrap_or(0)
        .wrapping_add(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    (value ^ (value >> 31)) % span.max(1)
}

impl Settings {
    fn identity(&self) -> StoreIdentity {
        StoreIdentity {
            endpoint: self.endpoint(),
            namespace: self.namespace.clone(),
            database: self.database.clone(),
            auth_level: match self.auth_level {
                AuthLevel::Root => StoreAuthLevel::Root,
                AuthLevel::Namespace => StoreAuthLevel::Namespace,
                AuthLevel::Database => StoreAuthLevel::Database,
            },
        }
    }

    /// The directory of the embedded store, when this setting is one.
    #[cfg(feature = "embedded")]
    fn embedded_path(&self) -> Option<&Path> {
        self.embedded.as_deref()
    }

    #[cfg(not(feature = "embedded"))]
    fn embedded_path(&self) -> Option<&Path> {
        None
    }

    /// Where the store lives, as the CLI shows it: a remote endpoint
    /// without its credentials, path, or query; an embedded store's whole
    /// address, since a local directory is no secret and is what an
    /// operator needs to see.
    fn endpoint(&self) -> String {
        if self.embedded_path().is_some() {
            self.host.clone()
        } else {
            sanitize_endpoint(&self.host)
        }
    }

    fn from_env() -> Result<Option<Self>, String> {
        let value = |name| std::env::var(name).ok();
        Self::from_values(
            value("SURREALDB_HOST"),
            value("SURREALDB_NAMESPACE"),
            value("SURREALDB_NAME"),
            value("SURREALDB_USER"),
            value("SURREALDB_PASSWORD"),
            value("SURREALDB_AUTH_LEVEL"),
        )
    }

    fn from_values(
        host: Option<String>,
        namespace: Option<String>,
        database: Option<String>,
        username: Option<String>,
        password: Option<String>,
        auth_level: Option<String>,
    ) -> Result<Option<Self>, String> {
        let clean = |value: Option<String>| {
            value.and_then(|value| {
                let value = value.trim().to_string();
                (!value.is_empty()).then_some(value)
            })
        };
        let (
            Some(host),
            Some(namespace),
            Some(database),
            Some(username),
            Some(password),
        ) = (
            clean(host),
            clean(namespace),
            clean(database),
            clean(username),
            clean(password),
        )
        else {
            return Ok(None);
        };
        if !host.starts_with("ws://") && !host.starts_with("wss://") {
            return Err("SURREALDB_HOST must be a ws:// or wss:// URL".into());
        }
        let auth_level = match clean(auth_level).as_deref() {
            None | Some("root") => AuthLevel::Root,
            Some("namespace") => AuthLevel::Namespace,
            Some("database") => AuthLevel::Database,
            Some(other) => {
                return Err(format!(
                    "SURREALDB_AUTH_LEVEL must be root, namespace, or database; got {other}"
                ));
            }
        };
        Ok(Some(Self {
            host,
            namespace,
            database,
            username,
            password,
            auth_level,
            #[cfg(feature = "embedded")]
            embedded: None,
        }))
    }

    /// The embedded store, where no remote one is named. A set
    /// `SURREALDB_HOST` asks for a remote store, complete or not, so an
    /// incomplete remote configuration stays unconfigured as it always was
    /// instead of quietly writing tasks to a local directory.
    #[cfg(feature = "embedded")]
    fn embedded_from_env() -> Result<Option<Self>, String> {
        Self::embedded_at(
            std::env::var("SURREALDB_HOST").ok().as_deref(),
            std::env::var_os("SPECDEV_DB_PATH"),
        )
    }

    /// The embedded store at `SPECDEV_DB_PATH` (default `db` in the specdev
    /// home, so a relocated home keeps its own store). `off` asks for no
    /// store at all. The path must be absolute: the server's working
    /// directory is no place to guess one from.
    #[cfg(feature = "embedded")]
    fn embedded_at(
        host: Option<&str>,
        db_path: Option<std::ffi::OsString>,
    ) -> Result<Option<Self>, String> {
        if host.is_some_and(|host| !host.trim().is_empty()) {
            return Ok(None);
        }
        let path = match db_path {
            Some(path) if path == "off" => return Ok(None),
            Some(path) if !path.is_empty() => PathBuf::from(path),
            _ => specdev_api::paths::home().join("db"),
        };
        if !path.is_absolute() {
            return Err(format!(
                "SPECDEV_DB_PATH must be an absolute path; got {}",
                path.display()
            ));
        }
        Ok(Some(Self {
            host: format!("surrealkv://{}", path.display()),
            namespace: "specdev".into(),
            database: "specdev".into(),
            username: String::new(),
            password: String::new(),
            auth_level: AuthLevel::Root,
            embedded: Some(path),
        }))
    }
}

async fn connect_to(settings: &Settings) -> surrealdb::Result<Surreal<Any>> {
    #[cfg(feature = "embedded")]
    if let Some(path) = settings.embedded_path() {
        return connect_embedded(settings, path).await;
    }
    let db = connect(&settings.host).await?;
    match settings.auth_level {
        AuthLevel::Root => {
            db.signin(Root {
                username: settings.username.clone(),
                password: settings.password.clone(),
            })
            .await?;
        }
        AuthLevel::Namespace => {
            db.signin(Namespace {
                namespace: settings.namespace.clone(),
                username: settings.username.clone(),
                password: settings.password.clone(),
            })
            .await?;
        }
        AuthLevel::Database => {
            db.signin(DatabaseAuth {
                namespace: settings.namespace.clone(),
                database: settings.database.clone(),
                username: settings.username.clone(),
                password: settings.password.clone(),
            })
            .await?;
        }
    }
    db.use_ns(&settings.namespace)
        .use_db(&settings.database)
        .await?;
    Ok(db)
}

/// Open the embedded store. A local engine starts with authentication
/// disabled, so there is no sign-in; its directory is this user's alone. The
/// schema is applied on every open, since the store outlives schema changes
/// and every `DEFINE` in it uses `OVERWRITE`.
#[cfg(feature = "embedded")]
async fn connect_embedded(
    settings: &Settings,
    path: &Path,
) -> surrealdb::Result<Surreal<Any>> {
    use std::os::unix::fs::DirBuilderExt;

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    let db = connect(&settings.host).await?;
    db.use_ns(&settings.namespace)
        .use_db(&settings.database)
        .await?;
    db.query(&*EMBEDDED_SCHEMA).await?.check()?;
    tracing::info!(path = %path.display(), "embedded store opened and schema applied");
    Ok(db)
}

/// Keep only the URL scheme and authority, and remove any user info. The
/// connection settings still require `ws://` or `wss://`, but accepting a bare
/// host here keeps this sanitizer safe for every value it may be given.
fn sanitize_endpoint(host: &str) -> String {
    let (scheme, rest) = match host.split_once("://") {
        Some((scheme, rest)) => (scheme, rest),
        None => ("", host),
    };
    let authority_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_len];
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if scheme.is_empty() {
        authority.to_string()
    } else {
        format!("{scheme}://{authority}")
    }
}

fn redact_error(message: &str, settings: &Settings) -> String {
    let endpoint = settings.endpoint();
    let message = message.replace(&settings.host, &endpoint);
    let mut secrets = [settings.username.as_str(), settings.password.as_str()];
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    secrets
        .into_iter()
        .filter(|secret| !secret.is_empty())
        .fold(message, |message, secret| {
            message.replace(secret, "[redacted]")
        })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn transient_store_messages_are_retryable_but_refusals_are_not() {
        for message in [
            "overloaded: the executor's isolate has no memory for this reply now; retry (isolate_memory)",
            "There was a problem with the key-value store: Transaction conflict: conflict (409). This transaction can be retried",
            "Transaction not found",
            "This transaction can be retried",
            "Transaction conflict",
            "isolate_memory",
            "overloaded",
        ] {
            assert!(
                is_retryable(&surrealdb::Error::internal(message.into())),
                "{message}"
            );
        }
        assert!(is_retryable(&surrealdb::Error::query(
            "write conflict".into(),
            Some(QueryError::TransactionConflict),
        )));
        assert!(is_retryable(&surrealdb::Error::not_found(
            "The transaction does not exist".into(),
            Some(NotFoundError::Transaction),
        )));
        // The cloud has returned this transient failure under validation and
        // beneath a context error; neither shape may bypass the retry loop.
        assert!(is_retryable(&surrealdb::Error::validation(
            "Transaction not found (store)".into(),
            None,
        )));
        let wrapped = surrealdb::Error::internal("mail write failed".into())
            .with_cause(surrealdb::Error::not_found(
                "The transaction does not exist".into(),
                Some(NotFoundError::Transaction),
            ));
        assert!(is_retryable(&wrapped));
        assert_eq!(retry_reason(&wrapped), Some("transaction_not_found"));
        for error in [
            surrealdb::Error::validation("parse error".into(), None),
            surrealdb::Error::validation("ASSERT expression failed".into(), None),
            surrealdb::Error::internal("ASSERT expression failed".into()),
            surrealdb::Error::thrown("ASSERT expression failed".into()),
            surrealdb::Error::validation(
                "ASSERT expression failed: Transaction not found".into(),
                None,
            ),
            surrealdb::Error::not_found(
                "The record does not exist".into(),
                Some(NotFoundError::Record {
                    id: "task:one".into(),
                }),
            ),
            surrealdb::Error::already_exists(
                "Database record `task:one` already exists".into(),
                None,
            ),
        ] {
            assert!(!is_retryable(&error), "{error}");
        }
    }

    #[tokio::test]
    async fn a_retry_reruns_the_whole_closure_until_the_third_attempt() {
        let mut attempts = 0;
        let mut operation = |_| {
            attempts += 1;
            let attempt = attempts;
            async move {
                if attempt < 3 {
                    Err(WriteError::Store(surrealdb::Error::internal(
                        "overloaded".into(),
                    )))
                } else {
                    Ok(attempt)
                }
            }
        };
        let result: Result<usize, WriteError<()>> =
            retry_store(&mut operation, (), "write").await;
        assert_eq!(result.unwrap(), 3);
        assert_eq!(attempts, 3);
    }

    #[tokio::test]
    async fn a_read_retries_without_waiting_for_the_write_gate() {
        let client = connect("mem://").await.unwrap();
        let database = Database {
            configuration: Configuration::Ready(settings()),
            client: Arc::new(Mutex::new(Some(client))),
            writes: Arc::new(Semaphore::new(1)),
        };
        let _permit = database
            .writes
            .clone()
            .acquire_owned()
            .await
            .expect("the database write gate is never closed");
        let mut attempts = 0;
        let operation = |_| {
            attempts += 1;
            let attempt = attempts;
            async move {
                if attempt < 3 {
                    Err(WriteError::Store(surrealdb::Error::validation(
                        "Transaction not found (store)".into(),
                        None,
                    )))
                } else {
                    Ok(attempt)
                }
            }
        };
        let result: Result<usize, WriteError<()>> =
            tokio::time::timeout(Duration::from_secs(2), database.read(operation))
                .await
                .expect("a read does not wait for the write gate");
        assert_eq!(result.unwrap(), 3);
        assert_eq!(attempts, 3);
    }

    #[tokio::test]
    async fn a_domain_version_conflict_is_not_retried() {
        let mut attempts = 0;
        let mut operation = |_| {
            attempts += 1;
            async move {
                Err(WriteError::Refused(crate::task::TaskError::Conflict {
                    current: 7,
                }))
            }
        };
        let result: Result<(), WriteError<crate::task::TaskError>> =
            retry_store(&mut operation, (), "write").await;
        assert!(matches!(
            result,
            Err(WriteError::Refused(crate::task::TaskError::Conflict {
                current: 7
            }))
        ));
        assert_eq!(attempts, 1);
    }

    #[tokio::test]
    async fn the_write_gate_keeps_one_whole_closure_active_at_a_time() {
        let gate = Arc::new(Semaphore::new(1));
        let client = connect("mem://").await.unwrap();
        let active = Arc::new(AtomicUsize::new(0));
        let most_active = Arc::new(AtomicUsize::new(0));
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let gate = gate.clone();
            let client = client.clone();
            let active = active.clone();
            let most_active = most_active.clone();
            tasks.push(tokio::spawn(async move {
                Database::write_on(&gate, &client, |_db| {
                    let active = active.clone();
                    let most_active = most_active.clone();
                    async move {
                        let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                        most_active.fetch_max(now, Ordering::SeqCst);
                        tokio::task::yield_now().await;
                        active.fetch_sub(1, Ordering::SeqCst);
                        Ok::<(), WriteError<()>>(())
                    }
                })
                .await
                .unwrap();
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(most_active.load(Ordering::SeqCst), 1);
    }

    fn settings() -> Settings {
        Settings::from_values(
            Some("wss://db.example".into()),
            Some("test".into()),
            Some("specdev".into()),
            Some("root".into()),
            Some("secret".into()),
            None,
        )
        .unwrap()
        .unwrap()
    }

    #[test]
    fn endpoint_identity_omits_credentials_paths_and_queries() {
        for (host, expected) in [
            (
                "ws://alice:secret@db.example:8000/rpc?token=secret#fragment",
                "ws://db.example:8000",
            ),
            ("wss://db.example:443/rpc", "wss://db.example:443"),
            ("ws://db.example:8000?token=secret", "ws://db.example:8000"),
            ("db.example:8000", "db.example:8000"),
        ] {
            assert_eq!(sanitize_endpoint(host), expected, "{host}");
        }

        let mut settings = settings();
        settings.host = "ws://alice:secret@db.example:8000/rpc?token=secret".into();
        settings.namespace = "specdev".into();
        settings.database = "tasks".into();
        let identity = settings.identity();
        assert_eq!(identity.endpoint, "ws://db.example:8000");
        assert_eq!(identity.namespace, "specdev");
        assert_eq!(identity.database, "tasks");
        assert_eq!(identity.auth_level, StoreAuthLevel::Root);
        let json = serde_json::to_string(&StoreHealth::Connected {
            endpoint: identity.endpoint,
            namespace: identity.namespace,
            database: identity.database,
            auth_level: identity.auth_level,
            version: "4.0.1".into(),
            round_trip_ms: 1.0,
        })
        .unwrap();
        assert!(!json.contains("alice"), "{json}");
        assert!(!json.contains("secret"), "{json}");
        assert!(!json.contains("/rpc"), "{json}");
    }

    #[test]
    fn missing_settings_are_unconfigured() {
        assert!(matches!(
            Settings::from_values(None, None, None, None, None, None),
            Ok(None)
        ));
        assert!(matches!(
            Settings::from_values(
                Some("wss://db.example".into()),
                None,
                Some("specdev".into()),
                Some("root".into()),
                Some("secret".into()),
                None,
            ),
            Ok(None)
        ));
    }

    #[test]
    fn auth_level_defaults_to_root_and_rejects_unknown_values() {
        assert_eq!(settings().auth_level, AuthLevel::Root);
        for (value, expected, wire) in [
            ("root", AuthLevel::Root, StoreAuthLevel::Root),
            ("namespace", AuthLevel::Namespace, StoreAuthLevel::Namespace),
            ("database", AuthLevel::Database, StoreAuthLevel::Database),
        ] {
            let parsed = Settings::from_values(
                Some("wss://db.example".into()),
                Some("test".into()),
                Some("specdev".into()),
                Some("user".into()),
                Some("secret".into()),
                Some(value.into()),
            )
            .unwrap()
            .unwrap();
            assert_eq!(parsed.auth_level, expected);
            assert_eq!(parsed.identity().auth_level, wire);
        }
        assert!(
            Settings::from_values(
                Some("wss://db.example".into()),
                Some("test".into()),
                Some("specdev".into()),
                Some("user".into()),
                Some("secret".into()),
                Some("record".into()),
            )
            .is_err()
        );
    }

    #[test]
    fn only_remote_websocket_endpoints_are_accepted() {
        for host in ["mem://", "http://db.example", "db.example"] {
            assert!(
                Settings::from_values(
                    Some(host.into()),
                    Some("test".into()),
                    Some("specdev".into()),
                    Some("root".into()),
                    Some("secret".into()),
                    None,
                )
                .is_err(),
                "{host}"
            );
        }
    }

    /// Where the embedded store lives and what it reports: `db` in the home
    /// by default, `SPECDEV_DB_PATH` elsewhere, none at all for `off`, and
    /// never in place of a remote host that is set.
    #[cfg(feature = "embedded")]
    #[test]
    fn the_embedded_store_follows_the_home_unless_moved_or_turned_off() {
        let at = |db_path: &str| Settings::embedded_at(None, Some(db_path.into()));
        let default = Settings::embedded_at(None, None).unwrap().unwrap();
        assert_eq!(
            default.embedded.as_deref(),
            Some(specdev_api::paths::home().join("db").as_path())
        );
        // An empty value is an unset one.
        assert_eq!(
            at("").unwrap().unwrap().host,
            format!(
                "surrealkv://{}",
                specdev_api::paths::home().join("db").display()
            )
        );

        let moved = at("/srv/specdev-db").unwrap().unwrap();
        assert_eq!(
            moved.embedded.as_deref(),
            Some(Path::new("/srv/specdev-db"))
        );
        assert_eq!(moved.host, "surrealkv:///srv/specdev-db");
        let identity = moved.identity();
        assert_eq!(identity.endpoint, "surrealkv:///srv/specdev-db");
        assert_eq!(
            (identity.namespace.as_str(), identity.database.as_str()),
            ("specdev", "specdev")
        );
        assert_eq!(identity.auth_level, StoreAuthLevel::Root);

        assert!(matches!(at("off"), Ok(None)));
        assert!(matches!(
            Settings::embedded_at(
                Some("ws://db.example:8000"),
                Some("/srv/db".into())
            ),
            Ok(None)
        ));
        let error = at("db")
            .err()
            .expect("a relative SPECDEV_DB_PATH is refused");
        assert!(error.contains("absolute"), "{error}");
    }

    #[tokio::test]
    async fn health_without_settings_is_unconfigured() {
        let database = Database {
            configuration: Configuration::Missing,
            client: Arc::new(Mutex::new(None)),
            writes: Arc::new(Semaphore::new(1)),
        };
        assert_eq!(database.health().await, StoreHealth::Unconfigured);
    }

    #[tokio::test]
    async fn invalid_settings_are_reported_without_connecting() {
        let database = Database {
            configuration: Configuration::Invalid("bad auth level".into()),
            client: Arc::new(Mutex::new(None)),
            writes: Arc::new(Semaphore::new(1)),
        };
        assert_eq!(
            database.health().await,
            StoreHealth::Error {
                message: "bad auth level".into()
            }
        );
    }

    #[tokio::test]
    async fn connection_failure_leaves_no_cached_client() {
        let mut settings = settings();
        settings.host = "ws://127.0.0.1:1".into();
        let database = Database {
            configuration: Configuration::Ready(settings),
            client: Arc::new(Mutex::new(None)),
            writes: Arc::new(Semaphore::new(1)),
        };
        assert!(matches!(database.health().await, StoreHealth::Error { .. }));
        assert!(database.client.lock().await.is_none());
        assert!(matches!(database.health().await, StoreHealth::Error { .. }));
        assert!(database.client.lock().await.is_none());
    }

    #[tokio::test]
    async fn cloud_health_connects_when_configured() {
        if std::env::var_os("SURREALDB_HOST").is_none() {
            eprintln!("skipping cloud health: SURREALDB_HOST is unset");
            return;
        }
        let mut settings = Settings::from_env()
            .expect("read SURREALDB_* settings")
            .expect("SURREALDB_HOST is set");
        // Root can select a throwaway namespace without creating records.
        // Scoped users keep their configured (test) namespace and database.
        if settings.auth_level == AuthLevel::Root {
            settings.namespace = format!("specdev_test_{}", std::process::id());
            settings.database = "health".into();
        }
        let database = Database {
            configuration: Configuration::Ready(settings),
            client: Arc::new(Mutex::new(None)),
            writes: Arc::new(Semaphore::new(1)),
        };
        let health = database.health().await;
        assert!(
            matches!(
                health,
                StoreHealth::Connected {
                    ref version,
                    ..
                } if version.starts_with('4')
            ),
            "{health:?}"
        );
    }

    #[test]
    fn errors_redact_credentials_and_sanitize_the_endpoint() {
        let mut settings = settings();
        settings.host = "ws://alice:secret@db.example:8000/rpc?token=secret".into();
        settings.username = "alice".into();
        settings.password = "secret".into();
        assert_eq!(
            redact_error(
                "connecting to ws://alice:secret@db.example:8000/rpc?token=secret failed for alice with secret",
                &settings,
            ),
            "connecting to ws://db.example:8000 failed for [redacted] with [redacted]"
        );
    }

    #[tokio::test]
    async fn client_without_settings_is_unconfigured_and_names_an_invalid_setting()
    {
        let database = Database {
            configuration: Configuration::Missing,
            client: Arc::new(Mutex::new(None)),
            writes: Arc::new(Semaphore::new(1)),
        };
        assert_eq!(
            database.client().await.unwrap_err(),
            ClientError::Unconfigured
        );
        let database = Database {
            configuration: Configuration::Invalid("bad auth level".into()),
            client: Arc::new(Mutex::new(None)),
            writes: Arc::new(Semaphore::new(1)),
        };
        assert_eq!(
            database.client().await.unwrap_err(),
            ClientError::Message("bad auth level".into())
        );
    }

    #[tokio::test]
    async fn client_reports_a_refused_connection_without_caching_it() {
        let mut settings = settings();
        settings.host = "ws://127.0.0.1:1".into();
        let database = Database {
            configuration: Configuration::Ready(settings),
            client: Arc::new(Mutex::new(None)),
            writes: Arc::new(Semaphore::new(1)),
        };
        assert!(matches!(
            database.client().await,
            Err(ClientError::Message(_))
        ));
        assert!(database.client.lock().await.is_none());
    }
}

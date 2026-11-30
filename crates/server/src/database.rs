//! Lazy remote SurrealDB connection. The server owns the credentials; the
//! CLI only sees health. A failed connection or probe drops the client so
//! the next request retries.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use specdev_api::routes::{StoreAuthLevel, StoreHealth, StoreIdentity};
use surrealdb::Surreal;
use surrealdb::engine::any::{Any, connect};
use surrealdb::opt::auth::{Database as DatabaseAuth, Namespace, Root};
use surrealdb::types::{NotFoundError, QueryError};
use tokio::sync::{Mutex, Semaphore};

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
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AuthLevel {
    Root,
    Namespace,
    Database,
}

impl Database {
    pub fn from_env() -> Self {
        let configuration = match Settings::from_env() {
            Ok(Some(settings)) => Configuration::Ready(settings),
            Ok(None) => Configuration::Missing,
            Err(message) => Configuration::Invalid(message),
        };
        Self {
            configuration,
            client: Arc::new(Mutex::new(None)),
            writes: Arc::new(Semaphore::new(1)),
        }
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

    /// Drop the cached client; the next operation reconnects.
    pub async fn disconnect(&self) {
        *self.client.lock().await = None;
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
                *cached = None;
                StoreHealth::Error {
                    message: redact_error(&error.to_string(), settings),
                }
            }
            Err(_) => {
                *cached = None;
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
            endpoint: sanitize_endpoint(&self.host),
            namespace: self.namespace.clone(),
            database: self.database.clone(),
            auth_level: match self.auth_level {
                AuthLevel::Root => StoreAuthLevel::Root,
                AuthLevel::Namespace => StoreAuthLevel::Namespace,
                AuthLevel::Database => StoreAuthLevel::Database,
            },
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
        }))
    }
}

async fn connect_to(settings: &Settings) -> surrealdb::Result<Surreal<Any>> {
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
    let endpoint = sanitize_endpoint(&settings.host);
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

//! Lazy remote SurrealDB connection. The server owns the credentials; the
//! CLI only sees health. A failed connection or probe drops the client so
//! the next request retries.

use std::sync::Arc;
use std::time::{Duration, Instant};

use specdev_api::v1::StoreHealth;
use surrealdb::Surreal;
use surrealdb::engine::any::{Any, connect};
use surrealdb::opt::auth::{Database as DatabaseAuth, Namespace, Root};
use tokio::sync::Mutex;

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Why [`Database::client`] handed out no client. The settings carry no
/// secret, so an invalid one is named; connection errors are redacted.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientError {
    Unconfigured,
    Message(String),
}

#[derive(Clone)]
pub struct Database {
    configuration: Configuration,
    client: Arc<Mutex<Option<Surreal<Any>>>>,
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
        }
    }

    /// No store settings, whatever the environment holds: for tests of
    /// what a route says without a store.
    #[cfg(test)]
    pub(crate) fn unconfigured() -> Self {
        Self {
            configuration: Configuration::Missing,
            client: Arc::new(Mutex::new(None)),
        }
    }

    pub fn configured(&self) -> bool {
        matches!(self.configuration, Configuration::Ready(_))
    }

    /// The connected client for store operations, connecting on first use.
    /// A failed connection is an error with the password redacted; nothing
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
            Ok(Err(error)) => Err(ClientError::Message(redact(
                &error.to_string(),
                &settings.password,
            ))),
            Err(_) => Err(ClientError::Message(format!(
                "database did not answer within {} s",
                PROBE_TIMEOUT.as_secs()
            ))),
        }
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
            Ok(Ok((version, round_trip_ms))) => StoreHealth::Connected {
                version,
                round_trip_ms,
            },
            Ok(Err(error)) => {
                *cached = None;
                StoreHealth::Error {
                    message: redact(&error.to_string(), &settings.password),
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

impl Settings {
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

fn redact(message: &str, password: &str) -> String {
    if password.is_empty() {
        message.to_string()
    } else {
        message.replace(password, "[redacted]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        for (value, expected) in [
            ("root", AuthLevel::Root),
            ("namespace", AuthLevel::Namespace),
            ("database", AuthLevel::Database),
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
        };
        assert_eq!(database.health().await, StoreHealth::Unconfigured);
    }

    #[tokio::test]
    async fn invalid_settings_are_reported_without_connecting() {
        let database = Database {
            configuration: Configuration::Invalid("bad auth level".into()),
            client: Arc::new(Mutex::new(None)),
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
        };
        let health = database.health().await;
        assert!(
            matches!(
                health,
                StoreHealth::Connected {
                    ref version,
                    round_trip_ms: _
                } if version.starts_with('4')
            ),
            "{health:?}"
        );
    }

    #[test]
    fn errors_redact_the_password() {
        assert_eq!(redact("bad secret", "secret"), "bad [redacted]");
        assert_eq!(redact("bad secret", ""), "bad secret");
    }

    #[tokio::test]
    async fn client_without_settings_is_unconfigured_and_names_an_invalid_setting()
    {
        let database = Database {
            configuration: Configuration::Missing,
            client: Arc::new(Mutex::new(None)),
        };
        assert_eq!(
            database.client().await.unwrap_err(),
            ClientError::Unconfigured
        );
        let database = Database {
            configuration: Configuration::Invalid("bad auth level".into()),
            client: Arc::new(Mutex::new(None)),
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
        };
        assert!(matches!(
            database.client().await,
            Err(ClientError::Message(_))
        ));
        assert!(database.client.lock().await.is_none());
    }
}

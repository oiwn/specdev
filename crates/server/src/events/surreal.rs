//! Telemetry events in the remote SurrealDB store. This is the only code
//! that writes SurrealQL for events: a file name reaches a statement only as
//! a bound parameter, and every event is stored under its own `id`.
//!
//! Every write is one transaction whose statements are each checked. A
//! failed statement does not stop the ones after it by itself, so the
//! transaction is cancelled here as soon as one fails, and nothing it wrote
//! is kept.

use std::collections::BTreeMap;
use std::future::Future;
#[cfg(test)]
use std::sync::Arc;

use serde_json::{Value, json};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use surrealdb::method::Transaction;
#[cfg(test)]
use tokio::sync::Semaphore;

use super::{BoxFuture, EventError, EventRepo};
use crate::database::{ClientError, Database, WriteError};

type Refusal = WriteError<EventError>;

impl From<surrealdb::Error> for Refusal {
    fn from(error: surrealdb::Error) -> Self {
        WriteError::Store(error)
    }
}

/// Stores each event of `$events` as the record its own `id` names; an
/// event read again replaces its record.
const LOAD: &str = "FOR $event IN $events { UPSERT type::record('event', $event.id) CONTENT $event }";
/// Moves a file's offset; the file's name is the record's key.
const SET_OFFSET: &str =
    "UPSERT type::record('event_offset', $file) SET offset = $offset";
const OFFSETS: &str = "SELECT record::id(id) AS file, offset FROM event_offset";
const FORGET: &str = "DELETE type::record('event_offset', $file)";
const CLEAR: &str = "DELETE event; DELETE event_offset";

/// Where the repository's client comes from.
enum Source {
    /// The server's lazy connection to the remote store.
    Lazy(Database),
    /// A client that is already connected: the tests run the repository on
    /// a SurrealDB in memory.
    #[cfg(test)]
    Connected {
        client: Surreal<Any>,
        writes: Arc<Semaphore>,
    },
}

/// The events in SurrealDB: the remote store in the server, through its
/// lazy client.
pub struct SurrealEvents {
    source: Source,
}

impl SurrealEvents {
    pub fn new(database: Database) -> Self {
        Self {
            source: Source::Lazy(database),
        }
    }

    /// The repository on a connected client.
    #[cfg(test)]
    pub(crate) fn on(client: Surreal<Any>) -> Self {
        Self {
            source: Source::Connected {
                client,
                writes: Arc::new(Semaphore::new(1)),
            },
        }
    }

    async fn write<T, F, Fut>(&self, operation: F) -> Result<T, Refusal>
    where
        F: FnMut(Surreal<Any>) -> Fut + Send,
        Fut: Future<Output = Result<T, Refusal>> + Send,
        T: Send,
        EventError: Send,
    {
        match &self.source {
            Source::Lazy(database) => database.write(operation).await,
            #[cfg(test)]
            Source::Connected { client, writes } => {
                Database::write_on(writes, client, operation).await
            }
        }
    }

    async fn read<T, F, Fut>(&self, operation: F) -> Result<T, Refusal>
    where
        F: FnMut(Surreal<Any>) -> Fut + Send,
        Fut: Future<Output = Result<T, Refusal>> + Send,
        T: Send,
        EventError: Send,
    {
        match &self.source {
            Source::Lazy(database) => database.read(operation).await,
            #[cfg(test)]
            Source::Connected { client, .. } => {
                Database::read_on(client, operation).await
            }
        }
    }

    /// A store failure ends the operation. The cached client is dropped so
    /// a stale session is never reused.
    async fn refused(&self, refusal: Refusal) -> EventError {
        match refusal {
            WriteError::Client(ClientError::Unconfigured) => {
                EventError::Unconfigured
            }
            WriteError::Client(ClientError::Message(message)) => {
                EventError::Store(message)
            }
            WriteError::Refused(error) => error,
            WriteError::Store(error) => {
                match &self.source {
                    Source::Lazy(database) => database.disconnect().await,
                    #[cfg(test)]
                    Source::Connected { .. } => {}
                }
                EventError::Store(error.to_string())
            }
        }
    }

    /// One checked statement in one gated, retryable transaction.
    async fn run(&self, sql: &'static str, vars: Value) -> Result<(), EventError> {
        match self
            .write(|db| {
                let vars = vars.clone();
                async move {
                    let tx = db.begin().await?;
                    let written = run(&tx, sql, vars).await.map_err(Into::into);
                    finish(tx, written).await
                }
            })
            .await
        {
            Ok(()) => Ok(()),
            Err(error) => Err(self.refused(error).await),
        }
    }
}

impl EventRepo for SurrealEvents {
    fn offsets(&self) -> BoxFuture<'_, Result<BTreeMap<String, i64>, EventError>> {
        Box::pin(async move {
            let result = self
                .read(|db| async move {
                    let rows = rows(&db, OFFSETS, json!({})).await?;
                    let mut offsets = BTreeMap::new();
                    for row in rows {
                        let (Some(file), Some(offset)) = (
                            row.get("file").and_then(Value::as_str),
                            row.get("offset").and_then(Value::as_i64),
                        ) else {
                            return Err(EventError::Store(format!(
                                "an unreadable offset row came from the store: {row}"
                            ))
                            .into());
                        };
                        offsets.insert(file.to_string(), offset);
                    }
                    Ok(offsets)
                })
                .await;
            match result {
                Ok(offsets) => Ok(offsets),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn load<'a>(
        &'a self,
        file: &'a str,
        offset: i64,
        events: &'a [Value],
    ) -> BoxFuture<'a, Result<(), EventError>> {
        Box::pin(async move {
            match self
                .write(|db| async move {
                    let tx = db.begin().await?;
                    let written = async {
                        if !events.is_empty() {
                            run(&tx, LOAD, json!({ "events": events })).await?;
                        }
                        run(
                            &tx,
                            SET_OFFSET,
                            json!({ "file": file, "offset": offset }),
                        )
                        .await?;
                        Ok(())
                    }
                    .await;
                    finish(tx, written).await
                })
                .await
            {
                Ok(()) => Ok(()),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn forget<'a>(
        &'a self,
        file: &'a str,
    ) -> BoxFuture<'a, Result<(), EventError>> {
        Box::pin(async move { self.run(FORGET, json!({ "file": file })).await })
    }

    fn clear(&self) -> BoxFuture<'_, Result<(), EventError>> {
        Box::pin(async move { self.run(CLEAR, json!({})).await })
    }
}

/// Run one statement in a transaction; a failed statement is an error.
async fn run(
    tx: &Transaction<Any>,
    sql: &str,
    vars: Value,
) -> Result<(), surrealdb::Error> {
    tx.query(sql).bind(vars).await?.check()?;
    Ok(())
}

/// Run statements on the client, each one checked, and return the rows of
/// the first.
async fn rows(
    db: &Surreal<Any>,
    sql: &str,
    vars: Value,
) -> Result<Vec<Value>, surrealdb::Error> {
    let mut response = db.query(sql).bind(vars).await?.check()?;
    response.take(0)
}

/// Commit when every statement succeeded; otherwise roll back and return
/// the error.
async fn finish(
    tx: Transaction<Any>,
    written: Result<(), Refusal>,
) -> Result<(), Refusal> {
    match written {
        Ok(()) => Ok(tx.commit().await.map(|_| ())?),
        Err(error) => {
            let _ = tx.cancel().await;
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::scenario;

    /// Two events as the reader hands them over.
    fn events(ids: &[&str]) -> Vec<Value> {
        ids.iter()
            .map(|id| json!({ "id": id, "v": 1, "kind": "cli.call" }))
            .collect()
    }

    /// Rows of one statement, run straight on the test database.
    async fn stored(db: &Surreal<Any>, sql: &str) -> Vec<Value> {
        rows(db, sql, json!({})).await.unwrap()
    }

    async fn count(db: &Surreal<Any>) -> u64 {
        stored(db, "SELECT count() FROM event GROUP ALL").await[0]["count"]
            .as_u64()
            .unwrap()
    }

    #[test]
    fn events_are_stored_once_under_their_ids_with_the_offset() {
        scenario(async {
            let db = crate::testkit::memory_db(crate::testkit::EVENT_SCHEMA).await;
            let repo = SurrealEvents::on(db.clone());
            assert!(repo.offsets().await.unwrap().is_empty());

            let first = events(&["0000000000001-aaaaaaaaaa"]);
            repo.load("calls-2026-11.jsonl", 40, &first).await.unwrap();
            assert_eq!(
                repo.offsets().await.unwrap(),
                BTreeMap::from([("calls-2026-11.jsonl".to_string(), 40)])
            );
            assert_eq!(
                stored(&db, "SELECT record::id(id) AS id, v, kind FROM event")
                    .await,
                [json!({
                    "id": "0000000000001-aaaaaaaaaa",
                    "v": 1,
                    "kind": "cli.call",
                })]
            );
            // A key that starts with digits comes back between backticks from
            // a plain `SELECT`; `record::id` above gives it as it is.
            assert_eq!(
                stored(&db, "SELECT id FROM event").await[0]["id"],
                "event:`0000000000001-aaaaaaaaaa`"
            );

            // Reading the same line again replaces its record; the offset follows.
            let again = [
                json!({ "id": "0000000000001-aaaaaaaaaa", "v": 1, "kind": "cli.call", "ms": 7 }),
            ];
            repo.load("calls-2026-11.jsonl", 80, &again).await.unwrap();
            assert_eq!(
                stored(&db, "SELECT ms FROM event").await,
                [json!({ "ms": 7 })]
            );
            assert_eq!(repo.offsets().await.unwrap()["calls-2026-11.jsonl"], 80);

            // Lines that are no events move the offset only.
            repo.load("calls-2026-11.jsonl", 99, &[]).await.unwrap();
            assert_eq!(count(&db).await, 1);
            repo.forget("calls-2026-11.jsonl").await.unwrap();
            assert!(repo.offsets().await.unwrap().is_empty());
        });
    }

    #[test]
    fn a_refused_write_keeps_neither_its_events_nor_its_offset() {
        scenario(async {
            let db = crate::testkit::memory_db(crate::testkit::EVENT_SCHEMA).await;
            let repo = SurrealEvents::on(db.clone());
            repo.load("a.jsonl", 10, &events(&["good"])).await.unwrap();

            // An event the store refuses, between two it would take.
            let mut mixed = events(&["one", "three"]);
            mixed.insert(1, json!({ "id": null, "v": 1 }));
            let error = repo.load("b.jsonl", 20, &mixed).await.unwrap_err();
            assert!(matches!(error, EventError::Store(_)), "{error}");
            assert_eq!(
                repo.offsets().await.unwrap(),
                BTreeMap::from([("a.jsonl".to_string(), 10)]),
                "nothing of the refused write is kept"
            );
            assert_eq!(count(&db).await, 1, "not even the events it would take");

            // The table and the offsets empty together.
            repo.load("b.jsonl", 20, &[]).await.unwrap();
            repo.clear().await.unwrap();
            assert!(repo.offsets().await.unwrap().is_empty());
            assert_eq!(count(&db).await, 0);
        });
    }

    /// The reader starts before anyone ran `surrealkit sync`, as on a
    /// server that is restarted first: the store takes the events into
    /// tables of its own, and the schema then applies over them.
    #[test]
    fn events_load_before_the_schema_is_applied_and_the_schema_then_takes() {
        scenario(async {
            let db = surrealdb::engine::any::connect("mem://").await.unwrap();
            db.use_ns("specdev").use_db("test").await.unwrap();
            let repo = SurrealEvents::on(db.clone());
            repo.load(
                "calls-2026-11.jsonl",
                30,
                &events(&["0000000000001-aaaaaaaaaa"]),
            )
            .await
            .unwrap();
            assert_eq!(repo.offsets().await.unwrap()["calls-2026-11.jsonl"], 30);

            db.query(crate::testkit::EVENT_SCHEMA)
                .await
                .unwrap()
                .check()
                .unwrap();
            assert_eq!(count(&db).await, 1);
            repo.load(
                "calls-2026-11.jsonl",
                60,
                &events(&["0000000000002-bbbbbbbbbb"]),
            )
            .await
            .unwrap();
            assert_eq!(count(&db).await, 2);
        });
    }

    /// A round trip through the cloud: events and their offsets. Runs only
    /// with `SURREALDB_HOST` set, in a throwaway namespace
    /// (`Database::throwaway`).
    #[tokio::test]
    async fn cloud_round_trip_stores_events_and_offsets() {
        let Some((database, namespace)) = Database::throwaway("events") else {
            eprintln!("skipping the cloud round trip: SURREALDB_HOST is unset");
            return;
        };
        let db = database
            .client()
            .await
            .expect("connect to the cloud")
            .clone();
        db.query(crate::testkit::EVENT_SCHEMA)
            .await
            .expect("apply the schema")
            .check()
            .expect("the schema statements");
        let repo = SurrealEvents::new(database);
        let first =
            events(&["0000000000001-aaaaaaaaaa", "0000000000002-bbbbbbbbbb"]);
        repo.load("round-trip.jsonl", 60, &first).await.unwrap();
        // Read again: the same two records.
        repo.load("round-trip.jsonl", 60, &first).await.unwrap();
        let count: Vec<Value> = db
            .query("SELECT count() FROM event GROUP ALL")
            .await
            .unwrap()
            .check()
            .unwrap()
            .take(0)
            .unwrap();
        assert_eq!(count[0]["count"], 2);
        assert_eq!(
            repo.offsets().await.unwrap(),
            BTreeMap::from([("round-trip.jsonl".to_string(), 60)])
        );
        repo.forget("round-trip.jsonl").await.unwrap();
        assert!(repo.offsets().await.unwrap().is_empty());
        repo.clear().await.unwrap();

        if let Some(namespace) = namespace {
            let _ = db
                .query(format!("REMOVE DATABASE events; REMOVE NS `{namespace}`;"))
                .await;
        }
    }
}

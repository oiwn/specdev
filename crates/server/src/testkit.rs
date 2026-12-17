//! Helpers for tests that run against a full SurrealDB in memory. The
//! engine comes from the `kv-mem` feature, a dev-dependency of this crate
//! only, so it is in test builds and in no release build.

use std::future::Future;

use surrealdb::Surreal;
use surrealdb::engine::any::{Any, connect};

/// The schema files, shared with the embedded store's startup.
pub(crate) use crate::database::{
    EVENT_SCHEMA, MAIL_SCHEMA, PROJECT_SCHEMA, TASK_SCHEMA,
};

/// A fresh SurrealDB in memory, with `schema` applied.
pub(crate) async fn memory_db(schema: &str) -> Surreal<Any> {
    let db = connect("mem://").await.unwrap();
    db.use_ns("specdev").use_db("test").await.unwrap();
    db.query(schema).await.unwrap().check().unwrap();
    db
}

/// Run a test's awaiting body: `scenario(async { … })`. It runs on a
/// thread with a 32 MiB stack and a current-thread runtime, because the
/// embedded engine's debug futures don't fit a test thread's default
/// 2 MiB. A panic inside is raised again on the test's thread.
pub(crate) fn scenario<F>(scenario: F)
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let thread = std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(scenario)
        })
        .unwrap();
    if let Err(payload) = thread.join() {
        std::panic::resume_unwind(payload);
    }
}

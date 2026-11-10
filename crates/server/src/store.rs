//! The server's cache: one in-memory SurrealDB (`kv-mem`), empty after
//! every start, so a restart is the migration. Every row carries its
//! project id and every query filters by it. Typed methods only: no raw
//! SurrealQL leaves this module.
//!
//! Tables: `meta` (schema and server version), `project` (one row per
//! resolved project), and `file`, `item`, `calls` for the code index (0029).

use specdev_api::trust::Project;
use specdev_api::v1;
use surrealdb::Surreal;
use surrealdb::engine::local::{Db, Mem};

/// Bumped when tables change. Diagnostic only while storage is in memory.
pub const SCHEMA: u32 = 1;

const BOOTSTRAP: &str = "
    DEFINE TABLE IF NOT EXISTS meta SCHEMALESS;
    DEFINE TABLE IF NOT EXISTS project SCHEMALESS;
    DEFINE TABLE IF NOT EXISTS file SCHEMALESS;
    DEFINE TABLE IF NOT EXISTS item SCHEMALESS;
    DEFINE TABLE IF NOT EXISTS calls TYPE RELATION SCHEMALESS;
    DEFINE INDEX IF NOT EXISTS file_project ON file FIELDS project;
    DEFINE INDEX IF NOT EXISTS item_project ON item FIELDS project;
    DEFINE INDEX IF NOT EXISTS calls_project ON calls FIELDS project;
    UPSERT meta:store SET schema = $schema, server = $server;
";

#[derive(Clone)]
pub struct Store {
    db: Surreal<Db>,
}

impl Store {
    pub async fn open() -> Result<Self, String> {
        let db = Surreal::new::<Mem>(()).await.map_err(|e| e.to_string())?;
        db.use_ns("specdev")
            .use_db("cache")
            .await
            .map_err(|e| e.to_string())?;
        db.query(BOOTSTRAP)
            .bind(("schema", i64::from(SCHEMA)))
            .bind(("server", env!("CARGO_PKG_VERSION")))
            .await
            .and_then(|response| response.check())
            .map_err(|e| e.to_string())?;
        Ok(Self { db })
    }

    /// Record that `project` was resolved: create its row on first sight,
    /// refresh name, root, and last-seen time after that.
    pub async fn touch(&self, project: &Project) -> Result<(), String> {
        self.db
            .query(
                "UPSERT type::record('project', $id) SET
                    name = $name,
                    root = $root,
                    first_seen = first_seen ?? time::now(),
                    last_seen = time::now()",
            )
            .bind(("id", project.id.clone()))
            .bind(("name", project.name.clone()))
            .bind(("root", project.root.display().to_string()))
            .await
            .and_then(|response| response.check())
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Drop every row of one project; other projects are untouched. The
    /// project's own row goes too and comes back on its next request.
    pub async fn reset(&self, project_id: &str) -> Result<(), String> {
        self.db
            .query(
                "DELETE calls WHERE project = $id;
                 DELETE item WHERE project = $id;
                 DELETE file WHERE project = $id;
                 DELETE type::record('project', $id);",
            )
            .bind(("id", project_id.to_string()))
            .await
            .and_then(|response| response.check())
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Row counts for status.
    pub async fn counts(&self) -> Result<(u64, u64, u64), String> {
        let mut response = self
            .db
            .query(
                "RETURN count((SELECT VALUE id FROM project));
                 RETURN count((SELECT VALUE id FROM file));
                 RETURN count((SELECT VALUE id FROM item));",
            )
            .await
            .map_err(|e| e.to_string())?;
        let mut take = |index| -> Result<u64, String> {
            let count: Option<i64> =
                response.take(index).map_err(|e| e.to_string())?;
            Ok(count.unwrap_or(0).max(0) as u64)
        };
        Ok((take(0)?, take(1)?, take(2)?))
    }
}

/// The store, or why it failed to open. The server keeps serving either
/// way; storage-backed routes answer 503 while it is failed.
#[derive(Clone)]
pub enum Storage {
    Ready(Store),
    Failed(String),
}

impl Storage {
    pub async fn open() -> Self {
        match Store::open().await {
            Ok(store) => Self::Ready(store),
            Err(error) => {
                tracing::error!(%error, "storage failed to open");
                Self::Failed(error)
            }
        }
    }

    pub fn store(&self) -> Result<&Store, String> {
        match self {
            Self::Ready(store) => Ok(store),
            Self::Failed(error) => Err(error.clone()),
        }
    }

    pub async fn status(&self) -> v1::Storage {
        let mut status = v1::Storage {
            engine: "mem".into(),
            schema: SCHEMA,
            projects: 0,
            files: 0,
            items: 0,
            error: None,
        };
        match self.store().map(Store::counts) {
            Ok(counts) => match counts.await {
                Ok((projects, files, items)) => {
                    status.projects = projects;
                    status.files = files;
                    status.items = items;
                }
                Err(error) => status.error = Some(error),
            },
            Err(error) => status.error = Some(error),
        }
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run a test future on a thread with the server's stack size; test
    /// threads get 2 MiB, too little for SurrealDB in debug builds.
    fn on_big_stack<F>(test: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(test);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    fn project(id: &str) -> Project {
        Project {
            id: id.into(),
            name: format!("name-{id}"),
            root: format!("/code/{id}").into(),
        }
    }

    /// A file row as 0029 will write it, so isolation can be checked now.
    async fn add_file(store: &Store, project_id: &str, path: &str) {
        store
            .db
            .query("CREATE file SET project = $project, path = $path")
            .bind(("project", project_id.to_string()))
            .bind(("path", path.to_string()))
            .await
            .unwrap()
            .check()
            .unwrap();
    }

    #[test]
    fn projects_are_isolated_and_reset_drops_only_one() {
        on_big_stack(isolation());
    }

    async fn isolation() {
        let store = Store::open().await.unwrap();
        assert_eq!(store.counts().await.unwrap(), (0, 0, 0));
        let (a, b) = (project("aaaa"), project("bbbb"));
        store.touch(&a).await.unwrap();
        store.touch(&a).await.unwrap();
        store.touch(&b).await.unwrap();
        // Same relative path in both projects: two separate rows.
        add_file(&store, &a.id, "src/lib.rs").await;
        add_file(&store, &b.id, "src/lib.rs").await;
        assert_eq!(store.counts().await.unwrap(), (2, 2, 0));

        store.reset(&a.id).await.unwrap();
        assert_eq!(store.counts().await.unwrap(), (1, 1, 0));
        let mut left = store
            .db
            .query("SELECT VALUE project FROM file")
            .await
            .unwrap();
        let left: Vec<String> = left.take(0).unwrap();
        assert_eq!(left, vec![b.id.clone()]);

        store.touch(&a).await.unwrap();
        assert_eq!(store.counts().await.unwrap(), (2, 1, 0));
    }

    #[test]
    fn touch_keeps_first_seen_and_meta_records_the_schema() {
        on_big_stack(first_seen_and_meta());
    }

    async fn first_seen_and_meta() {
        let store = Store::open().await.unwrap();
        let p = project("cccc");
        store.touch(&p).await.unwrap();
        let mut first = store
            .db
            .query("SELECT VALUE first_seen FROM type::record('project', 'cccc')")
            .await
            .unwrap();
        let first: Vec<surrealdb::types::Datetime> = first.take(0).unwrap();
        store.touch(&p).await.unwrap();
        let mut again = store
            .db
            .query("SELECT VALUE first_seen FROM type::record('project', 'cccc')")
            .await
            .unwrap();
        let again: Vec<surrealdb::types::Datetime> = again.take(0).unwrap();
        assert_eq!(first, again);
        let mut meta = store
            .db
            .query("SELECT VALUE schema FROM meta:store")
            .await
            .unwrap();
        let schema: Vec<i64> = meta.take(0).unwrap();
        assert_eq!(schema, vec![i64::from(SCHEMA)]);
    }

    #[tokio::test]
    async fn failed_storage_reports_its_error() {
        let storage = Storage::Failed("disk on fire".into());
        let status = storage.status().await;
        assert_eq!(status.error.as_deref(), Some("disk on fire"));
        assert!(storage.store().is_err());
    }
}

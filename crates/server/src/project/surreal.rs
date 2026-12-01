//! Project records in SurrealDB. Slugs are validated before they reach a
//! statement; every other value is bound. Each write is one atomic statement
//! through the database's serialized retry path.

use std::future::Future;
#[cfg(test)]
use std::sync::Arc;

use serde_json::{Map, Value, json};
use specdev_api::project::{Project, ProjectPatch};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
#[cfg(test)]
use tokio::sync::Semaphore;

use super::{
    BoxFuture, ProjectError, ProjectRepo, check_name, check_patch, check_slug,
};
use crate::database::{ClientError, Database, WriteError};
use crate::mail::now_ms;

const COLUMNS: &str = "slug, name, description, status, remote, created, updated";

type Refusal = WriteError<ProjectError>;

impl From<surrealdb::Error> for Refusal {
    fn from(error: surrealdb::Error) -> Self {
        WriteError::Store(error)
    }
}

/// Where the repository's client comes from.
enum Source {
    /// The server's lazy connection to the remote store.
    Lazy(Database),
    /// A client that is already connected: the tests run on `mem://`.
    #[cfg(test)]
    Connected {
        client: Surreal<Any>,
        writes: Arc<Semaphore>,
    },
}

/// The project repository in SurrealDB.
pub struct SurrealProjects {
    source: Source,
}

impl SurrealProjects {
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
        ProjectError: Send,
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
        ProjectError: Send,
    {
        match &self.source {
            Source::Lazy(database) => database.read(operation).await,
            #[cfg(test)]
            Source::Connected { client, .. } => {
                Database::read_on(client, operation).await
            }
        }
    }

    /// Drop a stale lazy client after a store failure.
    async fn refused(&self, refusal: Refusal) -> ProjectError {
        match refusal {
            WriteError::Client(ClientError::Unconfigured) => {
                ProjectError::Unconfigured
            }
            WriteError::Client(ClientError::Message(message)) => {
                ProjectError::Store(message)
            }
            WriteError::Refused(error) => error,
            WriteError::Store(error) => {
                match &self.source {
                    Source::Lazy(database) => database.disconnect().await,
                    #[cfg(test)]
                    Source::Connected { .. } => {}
                }
                ProjectError::Store(error.to_string())
            }
        }
    }

    async fn finish<T>(
        &self,
        result: Result<T, Refusal>,
    ) -> Result<T, ProjectError> {
        match result {
            Ok(value) => Ok(value),
            Err(error) => Err(self.refused(error).await),
        }
    }

    async fn load(
        &self,
        db: &Surreal<Any>,
        slug: &str,
    ) -> Result<Project, Refusal> {
        let sql =
            format!("SELECT {COLUMNS} FROM project WHERE slug = $slug LIMIT 1");
        let row = select_client(db, sql, json!({ "slug": slug }))
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| {
                ProjectError::NotFound(format!("no such project: {slug}"))
            })?;
        project_from_row(row).map_err(WriteError::from)
    }
}

impl ProjectRepo for SurrealProjects {
    fn ensure<'a>(
        &'a self,
        slug: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Project, ProjectError>> {
        Box::pin(async move {
            check_slug(slug)?;
            // `ensure` is also a repository operation, so validate its name
            // rather than trusting the HTTP resolver to have done so.
            check_name(name)?;
            let result = self.write(|db| async move {
                let at = now_ms();
                let sql = format!(
                    "CREATE type::record('project', $slug) SET slug = $slug, name = $name, \
                     description = '', status = 'active', created = $at, updated = $at \
                     RETURN {COLUMNS}"
                );
                match select_client(&db, sql, json!({ "slug": slug, "name": name, "at": at }))
                    .await
                {
                    Ok(rows) => rows
                        .into_iter()
                        .next()
                        .ok_or_else(|| {
                            ProjectError::Store("the store created no project".into())
                        })
                        .and_then(project_from_row)
                        .map_err(WriteError::from),
                    // Another server may have created the same slug after our
                    // attempt began. Ensuring is idempotent, so return it.
                    Err(error) if is_duplicate(&error) => self.load(&db, slug).await,
                    Err(error) => Err(error.into()),
                }
            })
            .await;
            self.finish(result).await
        })
    }

    fn get<'a>(
        &'a self,
        slug: &'a str,
    ) -> BoxFuture<'a, Result<Project, ProjectError>> {
        Box::pin(async move {
            check_slug(slug)?;
            let result = self
                .read(|db| async move { self.load(&db, slug).await })
                .await;
            self.finish(result).await
        })
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<Project>, ProjectError>> {
        Box::pin(async move {
            let result = self
                .read(|db| async move {
                    let sql =
                        format!("SELECT {COLUMNS} FROM project ORDER BY slug ASC");
                    select_client(&db, sql, Value::Null)
                        .await
                        .map_err(WriteError::from)
                        .and_then(|rows| {
                            rows.into_iter()
                                .map(|row| {
                                    project_from_row(row).map_err(WriteError::from)
                                })
                                .collect::<Result<Vec<_>, _>>()
                        })
                })
                .await;
            self.finish(result).await
        })
    }

    fn update<'a>(
        &'a self,
        slug: &'a str,
        patch: ProjectPatch,
    ) -> BoxFuture<'a, Result<Project, ProjectError>> {
        Box::pin(async move {
            check_slug(slug)?;
            check_patch(&patch)?;
            let result = self.write(|db| {
                let patch = patch.clone();
                async move {
                let at = now_ms();
                let (assignments, mut vars) = patch_assignment(&patch);
                vars.insert("slug".into(), json!(slug));
                vars.insert("at".into(), json!(at));
                let sql = format!(
                    "UPDATE project SET {assignments} WHERE slug = $slug RETURN {COLUMNS}"
                );
                select_client(&db, sql, Value::Object(vars))
                    .await?
                    .into_iter()
                    .next()
                    .ok_or_else(|| ProjectError::NotFound(format!("no such project: {slug}")))
                    .and_then(project_from_row)
                    .map_err(WriteError::from)
                }
            })
            .await;
            self.finish(result).await
        })
    }
}

/// Fixed SQL fragments and bound values for every supplied patch field.
fn patch_assignment(patch: &ProjectPatch) -> (String, Map<String, Value>) {
    let mut assignments = vec!["updated = $at".to_string()];
    let mut vars = Map::new();
    let mut add = |name: &str, value: Value| {
        assignments.push(format!("{name} = ${name}"));
        vars.insert(name.into(), value);
    };
    if let Some(name) = &patch.name {
        add("name", json!(name));
    }
    if let Some(description) = &patch.description {
        add("description", json!(description));
    }
    if let Some(status) = patch.status {
        add("status", json!(status.as_str()));
    }
    match &patch.remote {
        None => {}
        Some(None) => assignments.push("remote = NONE".into()),
        Some(Some(remote)) => add("remote", json!(remote)),
    }
    (assignments.join(", "), vars)
}

fn project_from_row(row: Value) -> Result<Project, ProjectError> {
    serde_json::from_value(row).map_err(|error| {
        ProjectError::Store(format!(
            "an unreadable row came from the store: {error}"
        ))
    })
}

/// A concurrent ensure may lose either the record-key or unique-slug race.
fn is_duplicate(error: &surrealdb::Error) -> bool {
    let text = error.to_string();
    (text.contains("Database record `project:") && text.contains("already exists"))
        || (text.contains("Database index `project_by_slug`")
            && text.contains("already contains"))
}

async fn select_client(
    db: &Surreal<Any>,
    sql: String,
    vars: Value,
) -> Result<Vec<Value>, surrealdb::Error> {
    let response = if vars.is_null() {
        db.query(sql).await?
    } else {
        db.query(sql).bind(vars).await?
    };
    let mut response = response.check()?;
    response.take(0)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use specdev_api::project::{
        MAX_DESCRIPTION, MAX_NAME, MAX_REMOTE, ProjectStatus,
    };

    use super::*;
    use crate::testkit::scenario;

    async fn projects() -> (SurrealProjects, Surreal<Any>) {
        let db = crate::testkit::memory_db(crate::testkit::PROJECT_SCHEMA).await;
        (SurrealProjects::on(db.clone()), db)
    }

    async fn rows(db: &Surreal<Any>, sql: &str) -> Vec<Value> {
        let mut response = db.query(sql).await.unwrap().check().unwrap();
        response.take(0).unwrap()
    }

    async fn count(db: &Surreal<Any>) -> u64 {
        rows(db, "SELECT count() FROM project GROUP ALL")
            .await
            .first()
            .and_then(|row| row.get("count"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    #[test]
    fn ensure_creates_a_default_record_and_is_idempotent() {
        scenario(async {
            let (repo, db) = projects().await;
            let created = repo.ensure("specdev", "specdev").await.unwrap();
            assert_eq!(created.slug, "specdev");
            assert_eq!(created.name, "specdev");
            assert_eq!(created.description, "");
            assert_eq!(created.status, ProjectStatus::Active);
            assert_eq!(created.remote, None);
            assert_eq!(created.created, created.updated);

            let again = repo.ensure("specdev", "A different name").await.unwrap();
            assert_eq!(again, created, "an existing project is unchanged");
            assert_eq!(repo.get("specdev").await.unwrap(), created);
            assert_eq!(count(&db).await, 1);
        });
    }

    #[test]
    fn ensure_accepts_a_hyphenated_slug() {
        scenario(async {
            let (repo, db) = projects().await;
            let created =
                repo.ensure("alpha-project", "alpha-project").await.unwrap();
            assert_eq!(created.slug, "alpha-project");
            assert_eq!(repo.ensure("alpha-project", "x").await.unwrap(), created);
            assert_eq!(count(&db).await, 1);
        });
    }

    #[test]
    fn concurrent_ensures_leave_one_record() {
        scenario(async {
            let (repo, db) = projects().await;
            let repo = Arc::new(repo);
            let mut attempts = Vec::new();
            for _ in 0..8 {
                let repo = repo.clone();
                attempts.push(tokio::spawn(async move {
                    repo.ensure("specdev", "specdev").await.unwrap()
                }));
            }
            let mut records = Vec::new();
            for attempt in attempts {
                records.push(attempt.await.unwrap());
            }
            assert!(records.iter().all(|record| *record == records[0]));
            assert_eq!(count(&db).await, 1);
        });
    }

    #[test]
    fn list_is_slug_ordered_and_get_hides_missing_or_invalid_slugs() {
        scenario(async {
            let (repo, _) = projects().await;
            assert!(repo.list().await.unwrap().is_empty());
            repo.ensure("zeta", "Zeta").await.unwrap();
            repo.ensure("alpha", "Alpha").await.unwrap();
            assert_eq!(
                repo.list()
                    .await
                    .unwrap()
                    .iter()
                    .map(|project| project.slug.as_str())
                    .collect::<Vec<_>>(),
                ["alpha", "zeta"]
            );
            assert!(matches!(
                repo.get("missing").await,
                Err(ProjectError::NotFound(_))
            ));
            assert!(matches!(
                repo.get("Not_Valid").await,
                Err(ProjectError::Invalid(_))
            ));
        });
    }

    #[test]
    fn update_changes_only_supplied_fields_and_can_clear_the_remote() {
        scenario(async {
            let (repo, _) = projects().await;
            let created = repo.ensure("specdev", "Specdev").await.unwrap();
            let patched = repo
                .update(
                    "specdev",
                    ProjectPatch {
                        name: Some("Specification Driven".into()),
                        description: Some("Stored project metadata.".into()),
                        status: Some(ProjectStatus::Paused),
                        remote: Some(Some(
                            "https://example.com/specdev.git".into(),
                        )),
                    },
                )
                .await
                .unwrap();
            assert_eq!(patched.slug, created.slug);
            assert_eq!(patched.name, "Specification Driven");
            assert_eq!(patched.description, "Stored project metadata.");
            assert_eq!(patched.status, ProjectStatus::Paused);
            assert_eq!(
                patched.remote.as_deref(),
                Some("https://example.com/specdev.git")
            );
            assert_eq!(patched.created, created.created);
            assert!(patched.updated >= created.updated);

            let renamed = repo
                .update(
                    "specdev",
                    ProjectPatch {
                        name: Some("Renamed".into()),
                        ..ProjectPatch::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(renamed.description, patched.description);
            assert_eq!(renamed.status, patched.status);
            assert_eq!(renamed.remote, patched.remote);

            let cleared = repo
                .update(
                    "specdev",
                    ProjectPatch {
                        remote: Some(None),
                        ..ProjectPatch::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(cleared.remote, None);
            assert_eq!(cleared.name, renamed.name);
            assert_eq!(repo.get("specdev").await.unwrap(), cleared);
        });
    }

    #[test]
    fn invalid_writes_and_missing_updates_are_refused() {
        scenario(async {
            let (repo, db) = projects().await;
            for slug in ["", "A", "-a", "a-", "a_b", &"a".repeat(33)] {
                assert!(matches!(
                    repo.ensure(slug, "name").await,
                    Err(ProjectError::Invalid(_))
                ));
            }
            assert!(matches!(
                repo.ensure("valid", "").await,
                Err(ProjectError::Invalid(_))
            ));
            assert!(matches!(
                repo.update("valid", ProjectPatch::default()).await,
                Err(ProjectError::Invalid(_))
            ));
            for patch in [
                ProjectPatch {
                    name: Some(String::new()),
                    ..ProjectPatch::default()
                },
                ProjectPatch {
                    name: Some("é".repeat(MAX_NAME + 1)),
                    ..ProjectPatch::default()
                },
                ProjectPatch {
                    description: Some("é".repeat(MAX_DESCRIPTION + 1)),
                    ..ProjectPatch::default()
                },
                ProjectPatch {
                    remote: Some(Some(String::new())),
                    ..ProjectPatch::default()
                },
                ProjectPatch {
                    remote: Some(Some("é".repeat(MAX_REMOTE + 1))),
                    ..ProjectPatch::default()
                },
            ] {
                assert!(matches!(
                    repo.update("valid", patch).await,
                    Err(ProjectError::Invalid(_))
                ));
            }
            assert!(matches!(
                repo.update(
                    "missing",
                    ProjectPatch {
                        name: Some("Missing".into()),
                        ..ProjectPatch::default()
                    }
                )
                .await,
                Err(ProjectError::NotFound(_))
            ));
            assert_eq!(count(&db).await, 0);
        });
    }

    #[test]
    fn the_schema_refuses_invalid_values_and_duplicate_slugs() {
        scenario(async {
            let (_, db) = projects().await;
            let create = |slug: &str, status: &str, name: &str| {
                format!(
                    "CREATE project SET slug = '{slug}', name = '{name}', \
                     description = '', status = '{status}', created = 1, updated = 1"
                )
            };
            for sql in [
                create("Bad", "active", "name"),
                create("-bad", "active", "name"),
                create("bad-", "active", "name"),
                create("bad_name", "active", "name"),
                create("valid", "unknown", "name"),
                create("valid", "active", ""),
            ] {
                assert!(db.query(&sql).await.unwrap().check().is_err(), "{sql}");
            }
            let valid = create("valid", "active", "name");
            db.query(&valid).await.unwrap().check().unwrap();
            let duplicate = "CREATE project:other SET slug = 'valid', name = 'other', description = '', status = 'active', created = 1, updated = 1";
            assert!(db.query(duplicate).await.unwrap().check().is_err());
            assert_eq!(count(&db).await, 1);
            assert_eq!(
                rows(&db, "SELECT slug, name FROM project").await,
                [json!({"slug": "valid", "name": "name"})]
            );
        });
    }

    #[test]
    fn patch_sql_uses_bound_values_and_none_for_a_cleared_remote() {
        let patch = ProjectPatch {
            name: Some("Name".into()),
            description: Some("Description".into()),
            status: Some(ProjectStatus::Archived),
            remote: Some(None),
        };
        let (assignments, vars) = patch_assignment(&patch);
        assert_eq!(
            assignments,
            "updated = $at, name = $name, description = $description, status = $status, remote = NONE"
        );
        assert_eq!(vars["name"], "Name");
        assert_eq!(vars["description"], "Description");
        assert_eq!(vars["status"], "archived");
        assert!(!vars.contains_key("remote"));
    }
}

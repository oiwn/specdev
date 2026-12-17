//! Project records in SurrealDB. Slugs are validated before they reach a
//! statement; every other value is bound. Each write is one statement, or
//! for a rename one transaction, through the database's serialized retry
//! path.

use std::future::Future;
#[cfg(test)]
use std::sync::Arc;

use serde_json::{Map, Value, json};
use specdev_api::project::{Project, ProjectPatch, ProjectRenamed};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use surrealdb::method::Transaction;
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

    fn rename<'a>(
        &'a self,
        from: &'a str,
        to: &'a str,
        dry_run: bool,
    ) -> BoxFuture<'a, Result<ProjectRenamed, ProjectError>> {
        Box::pin(async move {
            check_slug(from)?;
            check_slug(to)?;
            if from == to {
                return Err(ProjectError::Invalid(format!(
                    "the project is already named {from}; a rename needs a different slug"
                )));
            }
            let result = self
                .write(|db| async move {
                    let tx = db.begin().await?;
                    match rename_in(&tx, from, to, dry_run).await {
                        // A dry run wrote nothing; cancelling ends it.
                        Ok(renamed) if dry_run => {
                            let _ = tx.cancel().await;
                            Ok(renamed)
                        }
                        written => commit_unless_refused(tx, written).await,
                    }
                })
                .await;
            self.finish(result).await
        })
    }
}

/// One rename inside its transaction: the refusals, the counts, and unless
/// `dry_run` the writes. A project slug lives in these tables: the import
/// preflight in export.rs reads them, so change both together.
async fn rename_in(
    tx: &Transaction<Any>,
    from: &str,
    to: &str,
    dry_run: bool,
) -> Result<ProjectRenamed, Refusal> {
    let old = source_record(tx, from).await?;
    let [tasks, threads, messages, cursors] = moved_counts(tx, from).await?;
    if old.is_none() && tasks == 0 {
        return Err(
            ProjectError::NotFound(format!("no such project: {from}")).into()
        );
    }
    check_target(tx, to).await?;
    if !dry_run {
        move_project(tx, old.as_ref(), from, to, now_ms()).await?;
    }
    Ok(ProjectRenamed {
        from: from.into(),
        to: to.into(),
        dry_run,
        tasks,
        threads,
        messages,
        cursors,
    })
}

/// The project record keyed by `from`, when there is one.
async fn source_record(
    tx: &Transaction<Any>,
    from: &str,
) -> Result<Option<Project>, Refusal> {
    let sql = format!("SELECT {COLUMNS} FROM type::record('project', $from)");
    select_tx(tx, &sql, json!({ "from": from }))
        .await?
        .into_iter()
        .next()
        .map(project_from_row)
        .transpose()
        .map_err(WriteError::from)
}

/// How many tasks, threads, messages, and cursors carry the slug.
async fn moved_counts(
    tx: &Transaction<Any>,
    project: &str,
) -> Result<[u64; 4], Refusal> {
    let sql = concat!(
        "SELECT VALUE count() FROM task WHERE project = $project GROUP ALL;",
        "SELECT VALUE count() FROM thread WHERE project = $project GROUP ALL;",
        "SELECT VALUE count() FROM message WHERE project = $project GROUP ALL;",
        "SELECT VALUE count() FROM cursor WHERE project = $project GROUP ALL;"
    );
    let mut response = tx
        .query(sql)
        .bind(json!({ "project": project }))
        .await?
        .check()?;
    let mut counts = [0; 4];
    for (index, slot) in counts.iter_mut().enumerate() {
        let rows: Vec<u64> = response.take(index)?;
        *slot = rows.first().copied().unwrap_or(0);
    }
    Ok(counts)
}

/// The target must hold nothing: a task, thread, message, or cursor under it
/// refuses. Its project record alone does not; that is the empty shell a
/// first request from the renamed folder ensures, and the rename replaces it.
async fn check_target(tx: &Transaction<Any>, to: &str) -> Result<(), Refusal> {
    let sql = concat!(
        "SELECT VALUE short FROM task WHERE project = $to LIMIT 1;",
        "SELECT VALUE subject FROM thread WHERE project = $to LIMIT 1;",
        "SELECT VALUE thread FROM message WHERE project = $to LIMIT 1;",
        "SELECT VALUE reader FROM cursor WHERE project = $to LIMIT 1;"
    );
    let mut response = tx.query(sql).bind(json!({ "to": to })).await?.check()?;
    let tasks: Vec<String> = response.take(0)?;
    let threads: Vec<String> = response.take(1)?;
    let messages: Vec<String> = response.take(2)?;
    let cursors: Vec<String> = response.take(3)?;
    for (found, has) in [
        (tasks, "tasks"),
        (threads, "threads"),
        (messages, "messages"),
        (cursors, "cursors"),
    ] {
        if !found.is_empty() {
            return Err(taken(to, has).into());
        }
    }
    Ok(())
}

/// The target of a rename is in use.
fn taken(to: &str, has: &str) -> ProjectError {
    ProjectError::Conflict(format!(
        "project {to:?} is already in use: it has {has}"
    ))
}

/// Move the project record, then every task and mail row carrying the slug.
/// A source with tasks but no record gets one the way `ensure` writes it;
/// the name follows the slug only when it was the slug. A record under the
/// target slug, which holds no rows, is replaced. Only addresses ending in
/// `@<old>` are rewritten; those of other projects stay.
async fn move_project(
    tx: &Transaction<Any>,
    old: Option<&Project>,
    from: &str,
    to: &str,
    at: i64,
) -> Result<(), Refusal> {
    let (name, description, status, remote, created) = match old {
        Some(old) => (
            if old.name == from {
                to
            } else {
                old.name.as_str()
            },
            old.description.as_str(),
            old.status.as_str(),
            old.remote.as_deref(),
            old.created,
        ),
        None => (to, "", "active", None, at),
    };
    let mut vars = json!({
        "from": from,
        "to": to,
        "name": name,
        "description": description,
        "status": status,
        "created": created,
        "at": at,
    });
    let remote_sql = match remote {
        Some(remote) => {
            vars["remote"] = json!(remote);
            ", remote = $remote"
        }
        None => ", remote = NONE",
    };
    let sql = format!(
        "DELETE project WHERE slug = $to OR record::id(id) = $to; \
         CREATE type::record('project', $to) SET slug = $to, name = $name, \
         description = $description, status = $status, created = $created, \
         updated = $at{remote_sql}; \
         DELETE type::record('project', $from)"
    );
    run(tx, &sql, vars).await?;
    run(
        tx,
        "UPDATE task SET project = $to WHERE project = $from",
        json!({ "from": from, "to": to }),
    )
    .await?;
    run(tx, &move_mail(), address_vars(from, to)).await?;
    Ok(())
}

/// The three mail statements: each row's project, and the addresses ending
/// in `@<old>`, move to the new slug.
fn move_mail() -> String {
    format!(
        "UPDATE thread SET project = $to, participants = participants.map(|$a| {}), \
         created_by = {} WHERE project = $from; \
         UPDATE message SET project = $to, `from` = {}, `to` = {} WHERE project = $from; \
         UPDATE cursor SET project = $to, reader = {} WHERE project = $from",
        rewritten("$a"),
        rewritten("created_by"),
        rewritten("`from`"),
        rewritten("`to`"),
        rewritten("reader")
    )
}

/// `field` with a trailing `@<old>` replaced by `@<new>`; anything else stays.
fn rewritten(field: &str) -> String {
    format!(
        "IF string::ends_with({field}, $suffix) \
         THEN string::replace({field}, $suffix, $qualified) ELSE {field} END"
    )
}

/// The old and new address suffixes the mail statements replace.
fn address_vars(from: &str, to: &str) -> Value {
    json!({
        "from": from,
        "to": to,
        "suffix": format!("@{from}"),
        "qualified": format!("@{to}"),
    })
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

/// Run one or more statements in a transaction whose rows nobody reads; a
/// failed statement is an error.
async fn run(
    tx: &Transaction<Any>,
    sql: &str,
    vars: Value,
) -> Result<(), surrealdb::Error> {
    tx.query(sql).bind(vars).await?.check()?;
    Ok(())
}

/// Run one statement in a transaction and return its rows.
async fn select_tx(
    tx: &Transaction<Any>,
    sql: &str,
    vars: Value,
) -> Result<Vec<Value>, surrealdb::Error> {
    let mut response = tx.query(sql).bind(vars).await?.check()?;
    response.take(0)
}

/// Commit when every statement succeeded; otherwise roll back and return
/// the refusal.
async fn commit_unless_refused<T>(
    tx: Transaction<Any>,
    written: Result<T, Refusal>,
) -> Result<T, Refusal> {
    match written {
        Ok(value) => {
            tx.commit().await?;
            Ok(value)
        }
        Err(refusal) => {
            let _ = tx.cancel().await;
            Err(refusal)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use specdev_api::project::{
        MAX_DESCRIPTION, MAX_NAME, MAX_REMOTE, ProjectRenamed, ProjectStatus,
    };
    use specdev_api::routes::{Message, MessageKind};
    use specdev_api::task::{
        EventKind, Kind, Link, LinkKind, LinkRequest, ListQuery, NewTask, Priority,
        Risk, Task,
    };

    use super::*;
    use crate::mail::{Caller, MailError, MailRepo, NewThread, Post, SurrealMail};
    use crate::task::{SurrealTasks, TaskError, TaskRepo};
    use crate::testkit::scenario;

    async fn projects() -> (SurrealProjects, Surreal<Any>) {
        let db = crate::testkit::memory_db(crate::testkit::PROJECT_SCHEMA).await;
        (SurrealProjects::on(db.clone()), db)
    }

    /// A store with the project, mail, and task schemas, as the server has:
    /// what a rename moves.
    async fn full_store() -> (SurrealProjects, Surreal<Any>) {
        let schema = format!(
            "{}\n{}\n{}",
            crate::testkit::PROJECT_SCHEMA,
            crate::testkit::MAIL_SCHEMA,
            crate::testkit::TASK_SCHEMA
        );
        let db = crate::testkit::memory_db(&schema).await;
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

    /// Every row of one project, or of the whole store with `None`, to
    /// compare the store before and after.
    async fn snapshot(db: &Surreal<Any>, project: Option<&str>) -> Vec<Value> {
        let filter = |field: &str| {
            project
                .map_or_else(String::new, |_| format!("WHERE {field} = $project"))
        };
        let sql = format!(
            "SELECT * FROM project {} ORDER BY slug; \
             SELECT * FROM task {} ORDER BY short; \
             SELECT * FROM task_event {} ORDER BY id; \
             SELECT * FROM task_link {} ORDER BY id; \
             SELECT * FROM thread {} ORDER BY id; \
             SELECT * FROM message {} ORDER BY id; \
             SELECT * FROM cursor {} ORDER BY id",
            filter("slug"),
            filter("project"),
            filter("task.project"),
            filter("`in`.project"),
            filter("project"),
            filter("project"),
            filter("project")
        );
        let mut response = db
            .query(&sql)
            .bind(json!({ "project": project }))
            .await
            .unwrap()
            .check()
            .unwrap();
        let mut all = Vec::new();
        for index in 0..7 {
            let part: Vec<Value> = response.take(index).unwrap();
            all.extend(part);
        }
        all
    }

    fn new_task(title: &str, slug: &str) -> NewTask {
        NewTask {
            title: title.into(),
            slug: slug.into(),
            kind: Kind::Feature,
            priority: Priority::P2,
            risk: Risk::Safe,
            labels: vec!["api".into()],
            parent: None,
            source: None,
            scope: Vec::new(),
            body: String::new(),
            goal: String::new(),
            plan: String::new(),
            acceptance: String::new(),
        }
    }

    fn no_filters() -> ListQuery {
        ListQuery {
            status: None,
            kind: None,
            priority: None,
            label: None,
            assignee: None,
            updated_since: None,
        }
    }

    /// A thread without a task, straight in the store.
    async fn add_thread(db: &Surreal<Any>, project: &str) {
        db.query(
            "CREATE thread SET project = $project, subject = 's', participants = [$actor], \
             status = 'open', created_by = $actor, created = 1, updated = 1",
        )
        .bind(json!({ "project": project, "actor": format!("orch@{project}") }))
        .await
        .unwrap()
        .check()
        .unwrap();
    }

    /// What [`seed`] left in a project.
    struct Seeded {
        first: Task,
        second: Task,
        thread: String,
        messages: Vec<Message>,
    }

    /// Two linked tasks and a thread of three messages, through the real
    /// repositories: two between the project's own agents, one to `foreign`,
    /// an agent of another project. Both agents have read up to their last.
    async fn seed(db: &Surreal<Any>, project: &str, foreign: &str) -> Seeded {
        let tasks = SurrealTasks::on(db.clone());
        let first = tasks
            .create(project, "orch", new_task("First", "first-task"))
            .await
            .unwrap();
        let second = tasks
            .create(project, "orch", new_task("Second", "second-task"))
            .await
            .unwrap();
        tasks
            .link(
                project,
                "orch",
                &first.id,
                LinkRequest {
                    version: first.version,
                    to: second.id.clone(),
                    kind: LinkKind::Relates,
                    remove: false,
                },
            )
            .await
            .unwrap();
        let mail = SurrealMail::on(db.clone());
        let orch = Caller {
            project,
            name: "orch",
        };
        let coder = Caller {
            project,
            name: "coder",
        };
        let prompt = mail
            .create_thread(
                orch,
                NewThread {
                    to: "coder".into(),
                    subject: "Renaming".into(),
                    task: Some(first.id.clone()),
                    kind: MessageKind::Prompt,
                    body: "start".into(),
                },
            )
            .await
            .unwrap();
        let reply = mail
            .post(
                coder,
                Post {
                    thread: prompt.thread.clone(),
                    to: String::new(),
                    kind: MessageKind::Report,
                    body: "done".into(),
                    reply_to: Some(prompt.id.clone()),
                },
            )
            .await
            .unwrap()
            .message;
        let question = mail
            .post(
                orch,
                Post {
                    thread: prompt.thread.clone(),
                    to: foreign.into(),
                    kind: MessageKind::Question,
                    body: "which?".into(),
                    reply_to: None,
                },
            )
            .await
            .unwrap()
            .message;
        mail.mark_seen(coder, &prompt.thread, reply.created)
            .await
            .unwrap();
        mail.mark_seen(orch, &prompt.thread, question.created)
            .await
            .unwrap();
        Seeded {
            first,
            second,
            thread: prompt.thread.clone(),
            messages: vec![prompt, reply, question],
        }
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

    /// The moved counts of [`seed`]: two tasks, one thread, three messages,
    /// and two cursors.
    fn moved(from: &str, to: &str, dry_run: bool) -> ProjectRenamed {
        ProjectRenamed {
            from: from.into(),
            to: to.into(),
            dry_run,
            tasks: 2,
            threads: 1,
            messages: 3,
            cursors: 2,
        }
    }

    #[test]
    fn rename_moves_the_record_tasks_and_mail_and_leaves_other_projects_alone() {
        scenario(async {
            let (repo, db) = full_store().await;
            let old = repo.ensure("old", "old").await.unwrap();
            repo.ensure("other", "Other").await.unwrap();
            let seeded = seed(&db, "old", "tester@other").await;
            seed(&db, "other", "worker@old").await;
            let other_before = snapshot(&db, Some("other")).await;
            let tasks = SurrealTasks::on(db.clone());
            let tasks_before = tasks.list("old", no_filters()).await.unwrap();

            assert_eq!(
                repo.rename("old", "new", false).await.unwrap(),
                moved("old", "new", false)
            );

            // The record moved under the new slug; a name that was the slug
            // follows it and the rest stays.
            let new = repo.get("new").await.unwrap();
            assert_eq!(new.name, "new");
            assert_eq!(new.description, old.description);
            assert_eq!(new.status, old.status);
            assert_eq!(new.remote, old.remote);
            assert_eq!(new.created, old.created);
            assert!(new.updated >= old.updated);
            assert!(matches!(
                repo.get("old").await,
                Err(ProjectError::NotFound(_))
            ));

            // The same task records under the new project, untouched otherwise;
            // their history and links still resolve.
            assert!(tasks.list("old", no_filters()).await.unwrap().is_empty());
            let expected = tasks_before
                .iter()
                .cloned()
                .map(|task| Task {
                    project: "new".into(),
                    ..task
                })
                .collect::<Vec<_>>();
            assert_eq!(tasks.list("new", no_filters()).await.unwrap(), expected);
            let view = tasks.get("new", &seeded.first.id, None).await.unwrap();
            assert_eq!(
                view.links,
                [Link {
                    from: seeded.first.id.clone(),
                    to: seeded.second.id.clone(),
                    kind: LinkKind::Relates,
                }]
            );
            let events =
                tasks.events("new", "orch", &seeded.first.id).await.unwrap();
            assert_eq!(
                events.iter().map(|event| event.kind).collect::<Vec<_>>(),
                [EventKind::Created, EventKind::Set]
            );
            assert!(matches!(
                tasks.get("old", &seeded.first.id, None).await,
                Err(TaskError::NotFound(_))
            ));

            // The thread, its messages, and its cursors follow, addresses
            // included; an address of another project stays as it was.
            let mail = SurrealMail::on(db.clone());
            let view = mail
                .thread(
                    Caller {
                        project: "new",
                        name: "orch",
                    },
                    &seeded.thread,
                )
                .await
                .unwrap();
            assert_eq!(view.thread.project, "new");
            assert_eq!(
                view.thread.participants,
                ["orch@new", "coder@new", "tester@other"]
            );
            assert_eq!(view.thread.created_by, "orch@new");
            assert_eq!(view.thread.task.as_deref(), Some(seeded.first.id.as_str()));
            assert_eq!(
                view.messages
                    .iter()
                    .map(|message| (
                        message.project.as_str(),
                        message.from.as_str(),
                        message.to.as_str()
                    ))
                    .collect::<Vec<_>>(),
                [
                    ("new", "orch@new", "coder@new"),
                    ("new", "coder@new", ""),
                    ("new", "orch@new", "tester@other"),
                ]
            );
            // The cursors moved with their readers: coder has read up to the
            // reply, so only the question is new.
            let inbox = mail
                .inbox(Caller {
                    project: "new",
                    name: "coder",
                })
                .await
                .unwrap();
            assert_eq!(
                inbox
                    .iter()
                    .map(|entry| (
                        entry.thread.id.as_str(),
                        entry.unseen,
                        entry.latest.as_str()
                    ))
                    .collect::<Vec<_>>(),
                [(seeded.thread.as_str(), 1, seeded.messages[2].id.as_str())]
            );
            assert!(
                mail.inbox(Caller {
                    project: "new",
                    name: "orch"
                })
                .await
                .unwrap()
                .is_empty()
            );
            assert!(
                mail.inbox(Caller {
                    project: "old",
                    name: "coder"
                })
                .await
                .unwrap()
                .is_empty()
            );
            assert!(matches!(
                mail.thread(
                    Caller {
                        project: "old",
                        name: "orch"
                    },
                    &seeded.thread
                )
                .await,
                Err(MailError::NotFound(_))
            ));

            // Another project's rows are what they were, down to the address
            // of its own thread that still names the old slug.
            assert_eq!(snapshot(&db, Some("other")).await, other_before);
            // Nothing carries the old slug any more.
            for sql in [
                "SELECT * FROM task WHERE project = 'old'",
                "SELECT * FROM thread WHERE project = 'old'",
                "SELECT * FROM message WHERE project = 'old'",
                "SELECT * FROM cursor WHERE project = 'old'",
                "SELECT * FROM thread WHERE participants CONTAINS 'orch@old'",
                "SELECT * FROM message WHERE `from` = 'orch@old' OR `to` = 'coder@old'",
            ] {
                assert!(rows(&db, sql).await.is_empty(), "{sql}");
            }
        });
    }

    #[test]
    fn the_unique_indexes_follow_the_moved_tasks() {
        scenario(async {
            let (repo, db) = full_store().await;
            repo.ensure("old", "old").await.unwrap();
            let tasks = SurrealTasks::on(db.clone());
            let kept = tasks
                .create("old", "orch", new_task("Kept", "kept-task"))
                .await
                .unwrap();
            repo.rename("old", "new", false).await.unwrap();

            // The short id and the slug are taken under the new slug.
            let error = tasks
                .create("new", "orch", new_task("Again", "kept-task"))
                .await
                .unwrap_err();
            assert!(
                matches!(&error, TaskError::Invalid(text) if text.contains(&kept.id)),
                "{error}"
            );
            for duplicate in [
                format!("CREATE task SET short = '{}', project = 'new', title = 'Dup', kind = 'feature', status = 'draft', priority = 'p2', risk = 'safe', labels = [], scope = [], body = '', created = 1, updated = 1, version = 1", kept.id),
                "CREATE task SET short = 'zzzz', project = 'new', slug = 'kept-task', title = 'Dup', kind = 'feature', status = 'draft', priority = 'p2', risk = 'safe', labels = [], scope = [], body = '', created = 1, updated = 1, version = 1".to_string(),
                "CREATE project:dup SET slug = 'new', name = 'dup', description = '', status = 'active', created = 1, updated = 1".to_string(),
            ] {
                assert!(db.query(&duplicate).await.unwrap().check().is_err(), "{duplicate}");
            }

            // The old slug is free again: another project may reuse it.
            repo.ensure("old", "old").await.unwrap();
            let again = tasks
                .create("old", "orch", new_task("Again", "kept-task"))
                .await
                .unwrap();
            assert_eq!(
                (again.slug.as_deref(), again.project.as_str()),
                (Some("kept-task"), "old")
            );
        });
    }

    #[test]
    fn a_target_with_rows_is_refused_and_nothing_is_written() {
        scenario(async {
            let (repo, db) = full_store().await;
            repo.ensure("old", "old").await.unwrap();
            SurrealTasks::on(db.clone())
                .create("old", "orch", new_task("Kept", "kept-task"))
                .await
                .unwrap();
            // A target with a task, a thread, a message, or a cursor, each
            // behind a project record of its own.
            let targets = [
                ("has-task", "tasks"),
                ("has-thread", "threads"),
                ("has-message", "messages"),
                ("has-cursor", "cursors"),
            ];
            for (target, _) in targets {
                repo.ensure(target, "Has rows").await.unwrap();
            }
            SurrealTasks::on(db.clone())
                .create("has-task", "orch", new_task("Taken", "taken-task"))
                .await
                .unwrap();
            add_thread(&db, "has-thread").await;
            for sql in [
                "CREATE message SET project = 'has-message', thread = 'tabcde', \
                 `from` = 'orch@has-message', `to` = '', kind = 'note', body = 'x', created = 1",
                "CREATE cursor SET project = 'has-cursor', reader = 'orch@has-cursor', \
                 thread = 'tabcde', seen_at = 1",
            ] {
                db.query(sql).await.unwrap().check().unwrap();
            }
            let before = snapshot(&db, None).await;

            for (target, has) in targets {
                for dry_run in [false, true] {
                    let error =
                        repo.rename("old", target, dry_run).await.unwrap_err();
                    assert!(
                        matches!(&error, ProjectError::Conflict(text) if text.contains("already in use") && text.contains(has)),
                        "{target}: {error}"
                    );
                }
            }
            assert_eq!(snapshot(&db, None).await, before);
        });
    }

    #[test]
    fn an_empty_target_record_is_adopted() {
        scenario(async {
            let (repo, db) = full_store().await;
            repo.ensure("old", "old").await.unwrap();
            let source = repo
                .update(
                    "old",
                    ProjectPatch {
                        description: Some("Kept.".into()),
                        ..ProjectPatch::default()
                    },
                )
                .await
                .unwrap();
            // A first request from the renamed folder ensured the new slug,
            // as `task list` does.
            let shell = repo.ensure("new", "new").await.unwrap();

            // A dry run leaves the shell as it is.
            let preview = repo.rename("old", "new", true).await.unwrap();
            assert_eq!(
                preview,
                ProjectRenamed {
                    from: "old".into(),
                    to: "new".into(),
                    dry_run: true,
                    tasks: 0,
                    threads: 0,
                    messages: 0,
                    cursors: 0,
                }
            );
            assert_eq!(repo.get("new").await.unwrap(), shell);

            // The real move replaces the shell with the renamed record.
            repo.rename("old", "new", false).await.unwrap();
            let adopted = repo.get("new").await.unwrap();
            assert_eq!(
                (
                    adopted.slug.as_str(),
                    adopted.name.as_str(),
                    adopted.description.as_str()
                ),
                ("new", "new", "Kept.")
            );
            assert_eq!(
                (adopted.status, adopted.created),
                (source.status, source.created)
            );
            assert!(matches!(
                repo.get("old").await,
                Err(ProjectError::NotFound(_))
            ));
            assert_eq!(
                rows(&db, "SELECT slug FROM project").await,
                [json!({"slug": "new"})],
                "one record under the new slug"
            );
        });
    }

    #[test]
    fn a_missing_source_and_bad_slugs_are_refused_before_writing() {
        scenario(async {
            let (repo, db) = full_store().await;
            let long = "a".repeat(33);
            for (from, to) in [
                ("Bad", "fresh"),
                ("old", "Bad"),
                ("", "fresh"),
                ("old", "old"),
                (long.as_str(), "fresh"),
            ] {
                assert!(
                    matches!(
                        repo.rename(from, to, false).await,
                        Err(ProjectError::Invalid(_))
                    ),
                    "{from} -> {to}"
                );
            }

            // A source without a record and without tasks is missing, and
            // nothing is written for it.
            for dry_run in [false, true] {
                assert!(matches!(
                    repo.rename("missing", "fresh", dry_run).await,
                    Err(ProjectError::NotFound(_))
                ));
            }
            assert_eq!(count(&db).await, 0);

            // Mail alone does not make a project.
            add_thread(&db, "mail-only").await;
            let before = snapshot(&db, None).await;
            assert!(matches!(
                repo.rename("mail-only", "fresh", false).await,
                Err(ProjectError::NotFound(_))
            ));
            assert_eq!(snapshot(&db, None).await, before);

            let unconfigured =
                SurrealProjects::new(crate::database::Database::unconfigured());
            assert!(matches!(
                unconfigured.rename("old", "new", false).await,
                Err(ProjectError::Unconfigured)
            ));
        });
    }

    #[test]
    fn a_dry_run_counts_the_move_and_writes_nothing() {
        scenario(async {
            let (repo, db) = full_store().await;
            repo.ensure("old", "old").await.unwrap();
            repo.ensure("other", "Other").await.unwrap();
            seed(&db, "old", "tester@other").await;
            let before = snapshot(&db, None).await;

            let preview = repo.rename("old", "new", true).await.unwrap();
            assert_eq!(preview, moved("old", "new", true));
            assert_eq!(
                snapshot(&db, None).await,
                before,
                "a dry run writes nothing"
            );

            let real = repo.rename("old", "new", false).await.unwrap();
            assert_eq!(real, moved("old", "new", false));
            assert_ne!(snapshot(&db, None).await, before);
        });
    }

    #[test]
    fn tasks_without_a_record_gain_one_like_ensure_and_a_name_of_its_own_stays() {
        scenario(async {
            let (repo, db) = full_store().await;
            let tasks = SurrealTasks::on(db.clone());
            let bare = tasks
                .create("bare", "orch", new_task("Bare", "bare-task"))
                .await
                .unwrap();
            repo.rename("bare", "dressed", false).await.unwrap();
            let created = repo.get("dressed").await.unwrap();
            assert_eq!(
                (
                    created.slug.as_str(),
                    created.name.as_str(),
                    created.description.as_str()
                ),
                ("dressed", "dressed", "")
            );
            assert_eq!(
                (created.status, created.remote),
                (ProjectStatus::Active, None)
            );
            assert_eq!(created.created, created.updated);
            assert_eq!(
                tasks.get("dressed", &bare.id, None).await.unwrap().task["project"],
                "dressed"
            );

            // A record with a name of its own keeps it and the rest of its metadata.
            repo.ensure("named", "A Name").await.unwrap();
            let patched = repo
                .update(
                    "named",
                    ProjectPatch {
                        description: Some("Kept.".into()),
                        status: Some(ProjectStatus::Paused),
                        remote: Some(Some("https://example.com/named.git".into())),
                        ..ProjectPatch::default()
                    },
                )
                .await
                .unwrap();
            repo.rename("named", "called", false).await.unwrap();
            let renamed = repo.get("called").await.unwrap();
            assert_eq!(renamed.name, "A Name");
            assert_eq!(renamed.description, patched.description);
            assert_eq!(renamed.status, ProjectStatus::Paused);
            assert_eq!(
                renamed.remote.as_deref(),
                Some("https://example.com/named.git")
            );
            assert_eq!(renamed.created, patched.created);
            assert!(renamed.updated >= patched.updated);
            assert_eq!(
                rows(&db, "SELECT slug, name FROM project ORDER BY slug").await,
                [
                    json!({"slug": "called", "name": "A Name"}),
                    json!({"slug": "dressed", "name": "dressed"})
                ]
            );
        });
    }

    #[test]
    fn rename_sql_binds_every_value_and_rewrites_only_a_trailing_old_address() {
        let sql = move_mail();
        for table in ["UPDATE thread", "UPDATE message", "UPDATE cursor"] {
            assert!(sql.contains(table), "no {table} in {sql}");
        }
        for field in ["$a", "created_by", "`from`", "`to`", "reader"] {
            assert!(
                sql.contains(&format!("string::ends_with({field}, $suffix)")),
                "no rewrite of {field} in {sql}"
            );
        }
        assert!(sql.ends_with("WHERE project = $from"), "{sql}");
        assert!(
            !sql.contains('\''),
            "a literal reached the statement: {sql}"
        );
        let vars = address_vars("old", "new");
        assert_eq!(vars["suffix"], "@old");
        assert_eq!(vars["qualified"], "@new");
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

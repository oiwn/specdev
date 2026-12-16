//! Tasks in the remote SurrealDB store. This is the only code that writes
//! SurrealQL for tasks. Public ids are validated before they reach a
//! statement; every other value is a bound parameter. Each write runs in
//! one transaction.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
#[cfg(test)]
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use specdev_api::task::{
    ApproveRequest, CommentRequest, Conflict, EventKind, FieldChange, FilesReply,
    Link, LinkRequest, ListQuery, MoveRequest, NewTask, OverlapEventData,
    ScopeRequest, SetEventData, SetRequest, Stage, Status, Task, TaskEvent,
    TaskPatch,
};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use surrealdb::method::Transaction;
#[cfg(test)]
use tokio::sync::Semaphore;

use super::{
    BoxFuture, TaskError, TaskRepo, TaskView, check_approval_status, check_approve,
    check_comment, check_fields, check_files, check_link_request, check_list,
    check_move, check_name, check_new_task, check_scope_request,
    check_scope_status, check_set, check_task_id, check_transition, hidden,
    next_task_id, position, project_task, task_map, task_record,
};
use crate::database::{ClientError, Database, WriteError};
use crate::mail::{Ids, RandomIds, now_ms};

/// Attempts before a taken project-scoped id is reported instead of retried.
const ID_TRIES: usize = 8;

type Refusal = WriteError<TaskError>;

/// A task resolved by short id or slug inside one project.
#[derive(Debug, Clone)]
struct TaskRef {
    short: String,
    key: String,
    row: Value,
}

trait TaskRows {
    async fn task_rows(
        &self,
        sql: &str,
        vars: Value,
    ) -> Result<Vec<Value>, surrealdb::Error>;
}

impl TaskRows for Surreal<Any> {
    async fn task_rows(
        &self,
        sql: &str,
        vars: Value,
    ) -> Result<Vec<Value>, surrealdb::Error> {
        let mut response = self.query(sql).bind(vars).await?.check()?;
        response.take(0)
    }
}

impl TaskRows for Transaction<Any> {
    async fn task_rows(
        &self,
        sql: &str,
        vars: Value,
    ) -> Result<Vec<Value>, surrealdb::Error> {
        let mut response = self.query(sql).bind(vars).await?.check()?;
        response.take(0)
    }
}

/// Find the task holding a slug, optionally excluding the task being updated.
async fn slug_holder(
    tx: &Transaction<Any>,
    project: &str,
    slug: &str,
    excluding: Option<&str>,
) -> Result<Option<String>, Refusal> {
    let sql = if excluding.is_some() {
        "SELECT short FROM task WHERE project = $project AND slug = $slug \
         AND record::id(id) != $key LIMIT 1"
    } else {
        "SELECT short FROM task WHERE project = $project AND slug = $slug LIMIT 1"
    };
    let mut vars = json!({ "project": project, "slug": slug });
    if let Some(key) = excluding {
        vars["key"] = json!(key);
    }
    Ok(tx
        .task_rows(sql, vars)
        .await?
        .first()
        .and_then(|row| row.get("short"))
        .and_then(Value::as_str)
        .map(str::to_string))
}

fn duplicate_slug(slug: &str, holder: &str) -> TaskError {
    TaskError::Invalid(format!(
        "task slug {slug:?} is already used by task {holder}"
    ))
}

/// Resolve a short id first, then a slug, always within the caller's project.
async fn resolve_task(
    db: &impl TaskRows,
    project: &str,
    id: &str,
) -> Result<TaskRef, Refusal> {
    let mut rows = db
        .task_rows(
            "SELECT *, record::id(id) AS `key` FROM task \
             WHERE project = $project AND short = $id LIMIT 1",
            json!({ "project": project, "id": id }),
        )
        .await?;
    if rows.is_empty() {
        rows = db
            .task_rows(
                "SELECT *, record::id(id) AS `key` FROM task \
                 WHERE project = $project AND slug = $id LIMIT 1",
                json!({ "project": project, "id": id }),
            )
            .await?;
    }
    let row = rows.into_iter().next().ok_or_else(|| hidden(id))?;
    let short = text(&row, "short")?;
    let key = text(&row, "key")?;
    Ok(TaskRef { short, key, row })
}

impl From<surrealdb::Error> for Refusal {
    fn from(error: surrealdb::Error) -> Self {
        WriteError::Store(error)
    }
}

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

/// The task repository in SurrealDB: the remote store in the server,
/// through its lazy client.
pub struct SurrealTasks {
    source: Source,
    ids: Box<dyn Ids>,
}

impl SurrealTasks {
    pub fn new(database: Database) -> Self {
        Self {
            source: Source::Lazy(database),
            ids: Box::new(RandomIds::new()),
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
            ids: Box::new(RandomIds::new()),
        }
    }

    /// The repository with scripted ids.
    #[cfg(test)]
    pub(crate) fn with_ids(mut self, ids: Box<dyn Ids>) -> Self {
        self.ids = ids;
        self
    }

    async fn write<T, F, Fut>(&self, operation: F) -> Result<T, Refusal>
    where
        F: FnMut(Surreal<Any>) -> Fut + Send,
        Fut: Future<Output = Result<T, Refusal>> + Send,
        T: Send,
        TaskError: Send,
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
        TaskError: Send,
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
    async fn refused(&self, refusal: Refusal) -> TaskError {
        match refusal {
            WriteError::Client(ClientError::Unconfigured) => {
                TaskError::Unconfigured
            }
            WriteError::Client(ClientError::Message(message)) => {
                TaskError::Store(message)
            }
            WriteError::Refused(error) => error,
            WriteError::Store(error) => {
                match &self.source {
                    Source::Lazy(database) => database.disconnect().await,
                    #[cfg(test)]
                    Source::Connected { .. } => {}
                }
                TaskError::Store(error.to_string())
            }
        }
    }

    /// One attempt at creating a task and its history entry.
    async fn insert(
        &self,
        project: &str,
        actor: &str,
        new: &NewTask,
    ) -> Result<Task, Refusal> {
        self.write(|db| async move {
            let id = next_task_id(self.ids.as_ref());
            check_task_id(&id)?;
            let now = now_ms();
            let task = task_record(project, &id, new, now);
            let tx = db.begin().await?;
            let written = async {
                if let Some(holder) =
                    slug_holder(&tx, project, &new.slug, None).await?
                {
                    return Err(duplicate_slug(&new.slug, &holder).into());
                }
                let sql = format!(
                    "{} RETURN record::id(id) AS `key`",
                    task_statement(new)
                );
                let vars = json!({
                    "short": task.id,
                    "project": task.project,
                    "slug": task.slug,
                    "title": task.title,
                    "kind": task.kind.as_str(),
                    "priority": task.priority.as_str(),
                    "risk": task.risk.as_str(),
                    "labels": task.labels,
                    "parent": task.parent,
                    "source": task.source,
                    "scope": task.scope,
                    "body": task.body,
                    "at": now,
                });
                let mut response = tx.query(sql).bind(vars).await?.check()?;
                let rows: Vec<Value> = response.take(0)?;
                let key = rows
                    .first()
                    .and_then(|row| row.get("key"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        TaskError::Store(
                            "the store created a task without a record key".into(),
                        )
                    })?;
                run(
                    &tx,
                    "CREATE task_event SET task = type::record('task', $key), \
                     at = $at, actor = $actor, kind = 'created', body = ''",
                    json!({ "key": key, "at": now, "actor": actor }),
                )
                .await?;
                Ok(task)
            }
            .await;
            finish(tx, written).await
        })
        .await
    }

    async fn load(
        &self,
        db: &Surreal<Any>,
        project: &str,
        id: &str,
        fields: Option<&[String]>,
    ) -> Result<TaskView, Refusal> {
        let resolved = resolve_task(db, project, id).await?;
        let key = resolved.key;
        let task = task_from_row(resolved.row)?;

        // Both ends must be in the caller's project, even if a bypassing
        // writer created a cross-project relation.
        let sql = "SELECT `in`.short AS `from`, out.short AS `to`, kind \
                   FROM task_link \
                   WHERE (`in` = type::record('task', $key) \
                       OR out = type::record('task', $key)) \
                     AND `in`.project = $project AND out.project = $project \
                   ORDER BY kind ASC, `from` ASC, `to` ASC";
        let vars = json!({ "project": project, "key": key });
        let links = select_client(db, sql, vars)
            .await?
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<Link>, TaskError>>()?;
        Ok(TaskView {
            task: project_task(task_map(task)?, fields),
            links,
        })
    }

    async fn load_list(
        &self,
        db: &Surreal<Any>,
        project: &str,
        query: &ListQuery,
    ) -> Result<Vec<Task>, Refusal> {
        let mut clauses = vec!["project = $project"];
        let mut vars = Map::new();
        vars.insert("project".into(), json!(project));
        if let Some(status) = query.status {
            clauses.push("status = $status");
            vars.insert("status".into(), json!(status.as_str()));
        }
        if let Some(kind) = query.kind {
            clauses.push("kind = $kind");
            vars.insert("kind".into(), json!(kind.as_str()));
        }
        if let Some(priority) = query.priority {
            clauses.push("priority = $priority");
            vars.insert("priority".into(), json!(priority.as_str()));
        }
        if let Some(label) = &query.label {
            clauses.push("labels CONTAINS $label");
            vars.insert("label".into(), json!(label));
        }
        if let Some(assignee) = &query.assignee {
            clauses.push("assignee = $assignee");
            vars.insert("assignee".into(), json!(assignee));
        }
        if let Some(updated_since) = query.updated_since {
            clauses.push("updated > $updated_since");
            vars.insert("updated_since".into(), json!(updated_since));
        }
        // Only fixed fragments are formatted; every caller value is bound.
        let sql = format!(
            "SELECT * FROM task WHERE {} ORDER BY updated DESC, short ASC",
            clauses.join(" AND ")
        );
        select_client(db, &sql, Value::Object(vars))
            .await?
            .into_iter()
            .map(|row| task_from_row(row).map_err(Refusal::from))
            .collect()
    }

    async fn set_fields(
        &self,
        project: &str,
        actor: &str,
        id: &str,
        request: &SetRequest,
    ) -> Result<Task, Refusal> {
        self.write(|db| async move {
            let now = now_ms();
            let (assignments, vars, fields) = patch_assignment(&request.patch);
            let tx = db.begin().await?;
            let written = async {
                let resolved = resolve_task(&tx, project, id).await?;
                if let Some(slug) = &request.patch.slug
                    && let Some(holder) =
                        slug_holder(&tx, project, slug, Some(&resolved.key)).await?
                {
                    return Err(duplicate_slug(slug, &holder).into());
                }
                let changes = vars
                    .iter()
                    .filter(|(field, to)| {
                        field.as_str() != "body" && &resolved.row[*field] != *to
                    })
                    .map(|(field, to)| {
                        let from = resolved.row[field].clone();
                        (
                            field.clone(),
                            FieldChange {
                                from,
                                to: to.clone(),
                            },
                        )
                    })
                    .collect();
                let data = SetEventData {
                    fields,
                    intent: request.intent.clone(),
                    changes,
                };
                let (task, key) = update_versioned(
                    &tx,
                    project,
                    &resolved,
                    request.version,
                    &assignments,
                    Value::Object(vars),
                    now,
                )
                .await?;
                append_event(
                    &tx,
                    &key,
                    now,
                    actor,
                    EventKind::Set,
                    "",
                    Some(json!(data)),
                )
                .await?;
                Ok(task)
            }
            .await;
            finish(tx, written).await
        })
        .await
    }

    async fn delete_task(
        &self,
        project: &str,
        id: &str,
        version: u64,
    ) -> Result<String, Refusal> {
        self.write(|db| async move {
            let tx = db.begin().await?;
            let written = async {
                let resolved = resolve_task(&tx, project, id).await?;
                let current = task_from_row(resolved.row)?;
                if !matches!(current.status, Status::Done | Status::Dropped) {
                    return Err(TaskError::NotClosed(format!(
                        "task {} is {}; only done or dropped tasks can be deleted",
                        current.id, current.status
                    ))
                    .into());
                }
                if current.version != version {
                    return Err(TaskError::Conflict {
                        current: current.version,
                    }
                    .into());
                }
                run(
                    &tx,
                    "LET $task = type::record('task', $key); \
                     DELETE task_event WHERE task = $task; \
                     DELETE task_link WHERE `in` = $task OR out = $task; \
                     DELETE touches WHERE `in` = $task; \
                     DELETE $task",
                    json!({ "key": resolved.key }),
                )
                .await?;
                Ok(current.id)
            }
            .await;
            finish(tx, written).await
        })
        .await
    }

    async fn approve_task(
        &self,
        project: &str,
        actor: &str,
        id: &str,
        request: &ApproveRequest,
    ) -> Result<Task, Refusal> {
        self.write(|db| async move {
            let now = now_ms();
            let tx = db.begin().await?;
            let written = async {
                let resolved = resolve_task(&tx, project, id).await?;
                let current = task_from_row(resolved.row.clone())?;
                if current.version != request.version {
                    return Err(TaskError::Conflict {
                        current: current.version,
                    }
                    .into());
                }
                check_approval_status(&current)?;
                let (task, key) = update_versioned(
                    &tx,
                    project,
                    &resolved,
                    request.version,
                    "approved = true",
                    json!({}),
                    now,
                )
                .await?;
                append_event(
                    &tx,
                    &key,
                    now,
                    actor,
                    EventKind::DraftApproved,
                    "",
                    None,
                )
                .await?;
                Ok(task)
            }
            .await;
            finish(tx, written).await
        })
        .await
    }

    async fn write_scope(
        &self,
        project: &str,
        actor: &str,
        id: &str,
        request: &ScopeRequest,
    ) -> Result<Task, Refusal> {
        self.write(|db| async move {
            let now = now_ms();
            let tx = db.begin().await?;
            let written = async {
                let resolved = resolve_task(&tx, project, id).await?;
                let current = task_from_row(resolved.row.clone())?;
                if current.version != request.version {
                    return Err(TaskError::Conflict {
                        current: current.version,
                    }
                    .into());
                }
                check_scope_status(&current)?;
                for path in &request.remove {
                    if !current.scope.contains(path) {
                        return Err(TaskError::Invalid(format!(
                            "cannot remove {path:?}: it is not in the task's scope"
                        ))
                        .into());
                    }
                }
                let mut scope = current.scope.clone();
                for path in &request.add {
                    if !scope.contains(path) {
                        scope.push(path.clone());
                    }
                }
                scope.retain(|path| !request.remove.contains(path));
                let (task, key) = update_versioned(
                    &tx,
                    project,
                    &resolved,
                    request.version,
                    "scope = $scope",
                    json!({ "scope": scope }),
                    now,
                )
                .await?;
                append_event(
                    &tx,
                    &key,
                    now,
                    actor,
                    EventKind::Scope,
                    &request.reason,
                    Some(json!({ "add": request.add, "remove": request.remove })),
                )
                .await?;
                Ok(task)
            }
            .await;
            finish(tx, written).await
        })
        .await
    }

    async fn move_task(
        &self,
        project: &str,
        actor: &str,
        id: &str,
        request: &MoveRequest,
    ) -> Result<Task, Refusal> {
        self.write(|db| async move {
            let now = now_ms();
            let tx = db.begin().await?;
            let written = async {
                let resolved = resolve_task(&tx, project, id).await?;
                let current = task_from_row(resolved.row.clone())?;
                if current.version != request.version {
                    return Err(TaskError::Conflict {
                        current: current.version,
                    }
                    .into());
                }
                check_transition(&current, request)?;

                let attempts_changed = current.status == Status::InProgress
                    && current.stage == Some(Stage::Verify)
                    && request.status == Status::InProgress
                    && request.stage == Some(Stage::Fix);
                let attempts = if attempts_changed {
                    current.attempts.checked_add(1).ok_or_else(|| {
                        TaskError::Invalid(
                            "the task attempt count overflowed".into(),
                        )
                    })?
                } else {
                    current.attempts
                };
                let auto_blocked = attempts_changed
                    && request.max_attempts.is_some_and(|cap| attempts > cap);
                let target_status = if auto_blocked {
                    Status::Blocked
                } else {
                    request.status
                };
                let target_stage = if auto_blocked { None } else { request.stage };
                let blocked_reason = if auto_blocked {
                    Some(format!(
                        "repair budget exhausted after {attempts} attempts"
                    ))
                } else if target_status == Status::Blocked {
                    request.reason.clone()
                } else {
                    None
                };

                // A start (ready → in progress) takes one of the project's
                // slots and has to answer for the files it shares with the
                // tasks already there. Both are checked in the transaction
                // of the status change, so two agents starting at once
                // cannot both pass. A task that had no owner becomes the
                // actor's; an owner is never replaced (handing over is
                // `task set`). Coming back from approval or resuming from
                // blocked is no start: the CLI sends no limit or reason
                // with it, and what was accepted at the start stands.
                let starts = current.status == Status::Ready
                    && target_status == Status::InProgress;
                let mut overlaps = Vec::new();
                if starts {
                    overlaps =
                        check_start(&tx, project, &resolved.key, request).await?;
                }
                let owner =
                    starts && current.assignee.as_deref().is_none_or(str::is_empty);

                let mut assignments = vec!["status = $status".to_string()];
                if owner {
                    assignments.push("assignee = $assignee".to_string());
                }
                if target_stage.is_some() {
                    assignments.push("stage = $stage".to_string());
                } else {
                    assignments.push("stage = NONE".to_string());
                }
                if attempts_changed {
                    assignments.push("attempts = $attempts".to_string());
                }
                if target_status == Status::Blocked {
                    assignments
                        .push("blocked_reason = $blocked_reason".to_string());
                } else if current.status == Status::Blocked
                    || current.blocked_reason.is_some()
                {
                    assignments.push("blocked_reason = NONE".to_string());
                }
                if current.status == Status::Draft && target_status == Status::Ready
                {
                    assignments
                        .push("approved_scope = $approved_scope".to_string());
                }
                if current.status == Status::Ready
                    && target_status == Status::InProgress
                {
                    assignments.push("baseline = $baseline".to_string());
                }
                let mut vars = json!({
                    "status": target_status.as_str(),
                    "stage": target_stage.map(|stage| stage.as_str()),
                    "attempts": attempts,
                    "blocked_reason": blocked_reason,
                    "approved_scope": current.scope,
                    "baseline": request.baseline.clone().unwrap_or_default(),
                    "at": now,
                });
                if owner {
                    vars["assignee"] = json!(actor);
                }
                let (task, key) = update_versioned(
                    &tx,
                    project,
                    &resolved,
                    request.version,
                    &assignments.join(", "),
                    vars,
                    now,
                )
                .await?;

                let from = position(current.status, current.stage);
                let to = position(target_status, target_stage);
                let (kind, body, data) = match target_status {
                    Status::Done => {
                        (EventKind::Accepted, "", Some(json!({ "from": from })))
                    }
                    Status::Blocked => (
                        EventKind::Blocked,
                        blocked_reason.as_deref().unwrap_or_default(),
                        None,
                    ),
                    Status::Dropped => (
                        EventKind::Dropped,
                        request.reason.as_deref().unwrap_or_default(),
                        None,
                    ),
                    _ => {
                        let mut data = json!({ "from": from, "to": to });
                        if attempts_changed {
                            data["attempts"] = json!(attempts);
                        }
                        (EventKind::Transition, "", Some(data))
                    }
                };
                append_event(&tx, &key, now, actor, kind, body, data).await?;
                // Each event after the move gets a later time of its own, so
                // a timeline ordered by time shows the claim after the start.
                if owner {
                    append_event(
                        &tx,
                        &key,
                        now_ms(),
                        actor,
                        EventKind::Owner,
                        "",
                        None,
                    )
                    .await?;
                }
                if let Some(reason) = request.overlap_reason.as_deref() {
                    record_overlap(
                        &tx, project, actor, &resolved, &overlaps, reason,
                    )
                    .await?;
                }
                Ok(task)
            }
            .await;
            finish(tx, written).await
        })
        .await
    }

    /// Replace the task's `touches` edges with `files` in one transaction.
    /// Each path's `file` row is created for the project once and left as it
    /// is after; then the task's edges are deleted and made anew.
    async fn replace_files(
        &self,
        project: &str,
        id: &str,
        files: Vec<String>,
    ) -> Result<FilesReply, Refusal> {
        self.write(|db| {
            // The repository takes its own copy: a retry runs this again.
            let files = sorted(files.clone());
            async move {
                let tx = db.begin().await?;
                let written = async {
                    let resolved = resolve_task(&tx, project, id).await?;
                    let mut vars = json!({
                        "project": project,
                        "key": resolved.key,
                        "paths": files,
                    });
                    // Only generated variable names are formatted; every
                    // path is bound.
                    let mut sql = String::new();
                    for (index, path) in files.iter().enumerate() {
                        let name = format!("p{index}");
                        sql.push_str(&format!(
                            "UPSERT file SET project = $project, path = ${name} \
                             WHERE project = $project AND path = ${name}; "
                        ));
                        vars[name] = json!(path);
                    }
                    sql.push_str(
                        "LET $task = type::record('task', $key); \
                         DELETE touches WHERE `in` = $task; \
                         LET $files = (SELECT VALUE id FROM file \
                                       WHERE project = $project AND path IN $paths); \
                         RELATE $task->touches->$files",
                    );
                    run(&tx, &sql, vars).await?;
                    Ok(FilesReply {
                        task: resolved.short,
                        files,
                    })
                }
                .await;
                finish(tx, written).await
            }
        })
        .await
    }

    /// The files the task plans to change, as stored.
    async fn load_files(
        &self,
        db: &Surreal<Any>,
        project: &str,
        id: &str,
    ) -> Result<FilesReply, Refusal> {
        let resolved = resolve_task(db, project, id).await?;
        let sql = "SELECT VALUE out.path FROM touches \
                   WHERE `in` = type::record('task', $key)";
        let files =
            strings(select_client(db, sql, json!({ "key": resolved.key })).await?)?;
        Ok(FilesReply {
            task: resolved.short,
            files: sorted(files),
        })
    }

    async fn add_comment(
        &self,
        project: &str,
        actor: &str,
        id: &str,
        request: &CommentRequest,
    ) -> Result<TaskEvent, Refusal> {
        self.write(|db| async move {
            let now = now_ms();
            let tx = db.begin().await?;
            let written = async {
                let resolved = resolve_task(&tx, project, id).await?;
                let sql = "UPDATE task SET updated = $at \
                       WHERE project = $project AND short = $short \
                       RETURN *, record::id(id) AS `key`";
                let row = select_tx(
                    &tx,
                    sql,
                    json!({ "project": project, "short": resolved.short, "at": now }),
                )
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| hidden(id))?;
                let key = text(&row, "key")?;
                let event_id = append_event(
                    &tx,
                    &key,
                    now,
                    actor,
                    request.kind,
                    &request.body,
                    None,
                )
                .await?;
                Ok(TaskEvent {
                    id: event_id,
                    task: resolved.short,
                    at: now,
                    actor: actor.into(),
                    kind: request.kind,
                    body: request.body.clone(),
                    data: Value::Null,
                })
            }
            .await;
            finish(tx, written).await
        })
        .await
    }

    async fn load_events(
        &self,
        db: &Surreal<Any>,
        project: &str,
        id: &str,
    ) -> Result<Vec<TaskEvent>, Refusal> {
        let resolved = resolve_task(db, project, id).await?;
        let sql = "SELECT record::id(id) AS `key`, task.short AS task, at, actor, \
                   kind, body, data FROM task_event \
                   WHERE task = type::record('task', $key) \
                   ORDER BY at ASC, id ASC";
        select_client(db, sql, json!({ "key": resolved.key }))
            .await?
            .into_iter()
            .map(|row| task_event_from_row(row).map_err(Refusal::from))
            .collect()
    }

    async fn change_link(
        &self,
        project: &str,
        actor: &str,
        id: &str,
        request: &LinkRequest,
    ) -> Result<Task, Refusal> {
        self.write(|db| async move {
            let now = now_ms();
            let tx = db.begin().await?;
            let written = async {
                let source = resolve_task(&tx, project, id).await?;
                if source.short == request.to {
                    return Err(TaskError::Invalid(
                        "a task cannot link to itself".into(),
                    )
                    .into());
                }
                let target = resolve_task(&tx, project, &request.to).await?;
                let current = source
                    .row
                    .get("version")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| unreadable("no task version"))?;
                if current != request.version {
                    return Err(TaskError::Conflict { current }.into());
                }
                let relation_vars = json!({
                    "source": source.key,
                    "target": target.key,
                    "kind": request.kind.as_str(),
                });
                if request.remove {
                    run(
                    &tx,
                    "DELETE task_link WHERE `in` = type::record('task', $source) \
                     AND out = type::record('task', $target) AND kind = $kind",
                    relation_vars,
                )
                .await?;
                } else {
                    let sql = "SELECT VALUE id FROM task_link \
                           WHERE `in` = type::record('task', $source) \
                             AND out = type::record('task', $target) \
                             AND kind = $kind LIMIT 1";
                    if !select_tx(&tx, sql, relation_vars.clone()).await?.is_empty()
                    {
                        return Err(TaskError::Invalid(
                            "the link already exists".into(),
                        )
                        .into());
                    }
                    run(
                        &tx,
                        "LET $from = type::record('task', $source); \
                     LET $to = type::record('task', $target); \
                     RELATE $from->task_link->$to SET kind = $kind",
                        relation_vars,
                    )
                    .await
                    .map_err(|error| {
                        if is_duplicate_link(&error) {
                            WriteError::Refused(TaskError::Invalid(
                                "the link already exists".into(),
                            ))
                        } else {
                            WriteError::Store(error)
                        }
                    })?;
                }
                let (task, key) = update_versioned(
                    &tx,
                    project,
                    &source,
                    request.version,
                    "",
                    Value::Object(Map::new()),
                    now,
                )
                .await?;
                append_event(
                    &tx,
                    &key,
                    now,
                    actor,
                    EventKind::Set,
                    "",
                    Some(json!({
                        "link": request.kind.as_str(),
                        "to": target.short,
                        "removed": request.remove,
                    })),
                )
                .await?;
                Ok(task)
            }
            .await;
            finish(tx, written).await
        })
        .await
    }
}

impl TaskRepo for SurrealTasks {
    fn create<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        new: NewTask,
    ) -> BoxFuture<'a, Result<Task, TaskError>> {
        Box::pin(async move {
            check_new_task(actor, &new)?;
            let mut taken = None;
            for _ in 0..ID_TRIES {
                match self.insert(project, actor, &new).await {
                    Ok(task) => return Ok(task),
                    Err(error) if is_taken(&error) => taken = Some(error),
                    Err(error) => return Err(self.refused(error).await),
                }
            }
            Err(self.refused(taken.expect("a taken id")).await)
        })
    }

    fn get<'a>(
        &'a self,
        project: &'a str,
        id: &'a str,
        fields: Option<&'a [String]>,
    ) -> BoxFuture<'a, Result<TaskView, TaskError>> {
        Box::pin(async move {
            if let Some(fields) = fields {
                check_fields(fields)?;
            }
            let result = self
                .read(|db| async move { self.load(&db, project, id, fields).await })
                .await;
            match result {
                Ok(view) => Ok(view),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn list<'a>(
        &'a self,
        project: &'a str,
        query: ListQuery,
    ) -> BoxFuture<'a, Result<Vec<Task>, TaskError>> {
        Box::pin(async move {
            check_list(&query)?;
            let result = self
                .read(|db| {
                    let query = query.clone();
                    async move { self.load_list(&db, project, &query).await }
                })
                .await;
            match result {
                Ok(tasks) => Ok(tasks),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn update_fields<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: SetRequest,
    ) -> BoxFuture<'a, Result<Task, TaskError>> {
        Box::pin(async move {
            check_set(actor, &request)?;
            match self.set_fields(project, actor, id, &request).await {
                Ok(task) => Ok(task),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn delete<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        version: u64,
    ) -> BoxFuture<'a, Result<String, TaskError>> {
        Box::pin(async move {
            check_name(actor, "actor")?;
            match self.delete_task(project, id, version).await {
                Ok(id) => Ok(id),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn approve<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: ApproveRequest,
    ) -> BoxFuture<'a, Result<Task, TaskError>> {
        Box::pin(async move {
            check_approve(actor)?;
            match self.approve_task(project, actor, id, &request).await {
                Ok(task) => Ok(task),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn change_scope<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: ScopeRequest,
    ) -> BoxFuture<'a, Result<Task, TaskError>> {
        Box::pin(async move {
            check_scope_request(actor, &request)?;
            match self.write_scope(project, actor, id, &request).await {
                Ok(task) => Ok(task),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn transition<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: MoveRequest,
    ) -> BoxFuture<'a, Result<Task, TaskError>> {
        Box::pin(async move {
            check_move(actor, &request)?;
            match self.move_task(project, actor, id, &request).await {
                Ok(task) => Ok(task),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn comment<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: CommentRequest,
    ) -> BoxFuture<'a, Result<TaskEvent, TaskError>> {
        Box::pin(async move {
            check_comment(actor, &request)?;
            match self.add_comment(project, actor, id, &request).await {
                Ok(event) => Ok(event),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn events<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<TaskEvent>, TaskError>> {
        Box::pin(async move {
            check_name(actor, "the caller")?;
            let result = self
                .read(|db| async move { self.load_events(&db, project, id).await })
                .await;
            match result {
                Ok(events) => Ok(events),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn link<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: LinkRequest,
    ) -> BoxFuture<'a, Result<Task, TaskError>> {
        Box::pin(async move {
            check_link_request(&request)?;
            check_name(actor, "the caller")?;
            match self.change_link(project, actor, id, &request).await {
                Ok(task) => Ok(task),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn set_files<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        files: Vec<String>,
    ) -> BoxFuture<'a, Result<FilesReply, TaskError>> {
        Box::pin(async move {
            check_name(actor, "the caller")?;
            check_files(&files)?;
            match self.replace_files(project, id, files).await {
                Ok(reply) => Ok(reply),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn files<'a>(
        &'a self,
        project: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, Result<FilesReply, TaskError>> {
        Box::pin(async move {
            let result = self
                .read(|db| async move { self.load_files(&db, project, id).await })
                .await;
            match result {
                Ok(reply) => Ok(reply),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn conflicts<'a>(
        &'a self,
        project: &'a str,
        task: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Conflict>, TaskError>> {
        Box::pin(async move {
            let result = self
                .read(|db| async move { load_conflicts(&db, project, task).await })
                .await;
            match result {
                Ok(conflicts) => Ok(conflicts),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }
}

/// An in-progress task whose files meet another task's on `paths`.
struct Shared {
    short: String,
    key: String,
    paths: Vec<String>,
}

/// The checks on a task starting (ready → in progress), inside the move's
/// transaction: the project's limit, then the files the task shares with
/// the tasks already in progress. Returns those tasks once the start may go
/// ahead: there are no overlaps, or a reason was given for them.
async fn check_start(
    tx: &Transaction<Any>,
    project: &str,
    key: &str,
    request: &MoveRequest,
) -> Result<Vec<Shared>, Refusal> {
    // None and 0 both mean unlimited, so a CLI from before the setting is
    // never refused for it.
    let running = in_progress(tx, project, key).await?;
    if let Some(max) = request.max_in_progress
        && max > 0
        && running >= u64::from(max)
    {
        return Err(TaskError::Invalid(format!(
            "{} in progress; [pipeline] max_in_progress is {max} (0 = unlimited)",
            tasks(running)
        ))
        .into());
    }
    let shared = shared_files(tx, project, key).await?;
    if !shared.is_empty() && request.overlap_reason.is_none() {
        return Err(overlap_refusal(&shared).into());
    }
    Ok(shared)
}

/// How many tasks of the project other than `key` are in progress.
async fn in_progress(
    tx: &Transaction<Any>,
    project: &str,
    key: &str,
) -> Result<u64, Refusal> {
    let sql = "SELECT VALUE count() FROM task WHERE project = $project \
               AND status = 'in-progress' AND record::id(id) != $key GROUP ALL";
    let count = select_tx(tx, sql, json!({ "project": project, "key": key }))
        .await?
        .into_iter()
        .next()
        .and_then(|row| row.as_u64())
        .unwrap_or(0);
    Ok(count)
}

/// The files `key` shares with the project's other tasks in progress: one
/// [`Shared`] per task, the tasks by short id and each with its paths
/// sorted. One statement: every edge of another in-progress task that ends
/// on a file `key` also has an edge to.
async fn shared_files(
    tx: &Transaction<Any>,
    project: &str,
    key: &str,
) -> Result<Vec<Shared>, Refusal> {
    let sql = "SELECT `in`.short AS `short`, record::id(`in`) AS `key`, \
               out.path AS `path` FROM touches \
               WHERE `in` != type::record('task', $key) \
                 AND `in`.project = $project AND `in`.status = 'in-progress' \
                 AND out IN (SELECT VALUE out FROM touches \
                             WHERE `in` = type::record('task', $key))";
    let mut shared: BTreeMap<String, (String, BTreeSet<String>)> = BTreeMap::new();
    for row in select_tx(tx, sql, json!({ "project": project, "key": key })).await?
    {
        let key = text(&row, "key")?;
        let short = text(&row, "short")?;
        let path = text(&row, "path")?;
        let entry = shared.entry(short).or_insert((key, BTreeSet::new()));
        entry.1.insert(path);
    }
    Ok(shared
        .into_iter()
        .map(|(short, (key, paths))| Shared {
            short,
            key,
            paths: paths.into_iter().collect(),
        })
        .collect())
}

/// `1 task`, `2 tasks`.
fn tasks(count: u64) -> String {
    if count == 1 {
        "1 task".into()
    } else {
        format!("{count} tasks")
    }
}

/// Why a start on files an in-progress task also plans to change is
/// refused: each task with the files it shares, and the way to go ahead.
fn overlap_refusal(shared: &[Shared]) -> TaskError {
    let listed = shared
        .iter()
        .map(|shared| format!("{} ({})", shared.short, shared.paths.join(", ")))
        .collect::<Vec<_>>()
        .join(", ");
    TaskError::Invalid(format!(
        "the task's files overlap tasks in progress: {listed}; \
         start again with --overlap \"<reason>\" to record why"
    ))
}

/// Record a start that went ahead although the task's files overlap tasks
/// in progress: one `overlap` event on the started task, naming every task
/// it shares files with, and one on each of those, naming the started task.
/// Those tasks' history grew, so like a comment it advances `updated`
/// there, never `version`. Nothing is written without an overlap.
async fn record_overlap(
    tx: &Transaction<Any>,
    project: &str,
    actor: &str,
    started: &TaskRef,
    overlaps: &[Shared],
    reason: &str,
) -> Result<(), Refusal> {
    if overlaps.is_empty() {
        return Ok(());
    }
    let mut paths: Vec<String> = overlaps
        .iter()
        .flat_map(|shared| shared.paths.iter().cloned())
        .collect();
    paths.sort();
    let data = OverlapEventData {
        reason: reason.into(),
        with: overlaps.iter().map(|shared| shared.short.clone()).collect(),
        paths,
    };
    append_event(
        tx,
        &started.key,
        now_ms(),
        actor,
        EventKind::Overlap,
        "",
        Some(json!(data)),
    )
    .await?;
    for shared in overlaps {
        let data = OverlapEventData {
            reason: reason.into(),
            with: vec![started.short.clone()],
            paths: shared.paths.clone(),
        };
        let at = now_ms();
        run(
            tx,
            "UPDATE task SET updated = $at \
             WHERE project = $project AND record::id(id) = $key",
            json!({ "at": at, "project": project, "key": shared.key }),
        )
        .await?;
        append_event(
            tx,
            &shared.key,
            at,
            actor,
            EventKind::Overlap,
            "",
            Some(json!(data)),
        )
        .await?;
    }
    Ok(())
}

/// Every pair of the project's tasks that are neither done nor dropped and
/// share a file. The store returns each edge of those tasks once and the
/// pairs are made here; a `BTreeMap` of files gives each pair its paths in
/// order, and the pairs themselves ordered by the lower short id, then the
/// higher. With `task`, only the pairs that include it.
async fn load_conflicts(
    db: &Surreal<Any>,
    project: &str,
    task: Option<&str>,
) -> Result<Vec<Conflict>, Refusal> {
    let only = match task {
        Some(task) => Some(resolve_task(db, project, task).await?.short),
        None => None,
    };
    let sql = "SELECT `in`.short AS `short`, out.path AS `path` FROM touches \
               WHERE `in`.project = $project \
                 AND `in`.status NOT IN ['done', 'dropped']";
    let mut named: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for row in select_client(db, sql, json!({ "project": project })).await? {
        named
            .entry(text(&row, "path")?)
            .or_default()
            .insert(text(&row, "short")?);
    }
    let mut pairs: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (path, tasks) in named {
        for (index, a) in tasks.iter().enumerate() {
            for b in tasks.iter().skip(index + 1) {
                pairs
                    .entry((a.clone(), b.clone()))
                    .or_default()
                    .push(path.clone());
            }
        }
    }
    Ok(pairs
        .into_iter()
        .filter(|((a, b), _)| {
            only.as_deref().is_none_or(|only| a == only || b == only)
        })
        .map(|((a, b), paths)| Conflict { a, b, paths })
        .collect())
}

/// A stored file set as [`FilesReply`] promises it: distinct and sorted.
fn sorted(mut files: Vec<String>) -> Vec<String> {
    files.sort();
    files.dedup();
    files
}

/// Every row of a `SELECT VALUE` statement as a string.
fn strings(rows: Vec<Value>) -> Result<Vec<String>, TaskError> {
    rows.into_iter()
        .map(|row| {
            row.as_str()
                .map(str::to_string)
                .ok_or_else(|| unreadable("not a string"))
        })
        .collect()
}

/// Fixed SQL fragments and bound values for every field present in a patch.
fn patch_assignment(
    patch: &TaskPatch,
) -> (String, Map<String, Value>, Vec<String>) {
    let mut assignments = Vec::new();
    let mut vars = Map::new();
    let mut fields = Vec::new();
    let mut add = |name: &str, value: Value| {
        assignments.push(format!("{name} = ${name}"));
        vars.insert(name.into(), value);
        fields.push(name.into());
    };
    if let Some(slug) = &patch.slug {
        add("slug", json!(slug));
    }
    if let Some(title) = &patch.title {
        add("title", json!(title));
    }
    if let Some(kind) = patch.kind {
        add("kind", json!(kind.as_str()));
    }
    if let Some(priority) = patch.priority {
        add("priority", json!(priority.as_str()));
    }
    if let Some(risk) = patch.risk {
        add("risk", json!(risk.as_str()));
    }
    if let Some(grade) = &patch.grade {
        add("grade", json!(grade));
    }
    if let Some(labels) = &patch.labels {
        add("labels", json!(labels));
    }
    if let Some(assignee) = &patch.assignee {
        add("assignee", json!(assignee));
    }
    if let Some(parent) = &patch.parent {
        add("parent", json!(parent));
    }
    if let Some(source) = &patch.source {
        add("source", json!(source));
    }
    if let Some(scope) = &patch.scope {
        add("scope", json!(scope));
    }
    if let Some(body) = &patch.body {
        add("body", json!(body));
    }
    (assignments.join(", "), vars, fields)
}

/// The atomic version check and update shared by set, transition, and link.
async fn update_versioned(
    tx: &Transaction<Any>,
    project: &str,
    task: &TaskRef,
    version: u64,
    assignments: &str,
    vars: Value,
    at: i64,
) -> Result<(Task, String), Refusal> {
    let mut vars = vars
        .as_object()
        .cloned()
        .ok_or_else(|| unreadable("update variables are not an object"))?;
    vars.insert("project".into(), json!(project));
    vars.insert("key".into(), json!(task.key));
    vars.insert("version".into(), json!(version));
    vars.insert("at".into(), json!(at));
    let mutation = if assignments.is_empty() {
        "version = version + 1, updated = $at".to_string()
    } else {
        format!("{assignments}, version = version + 1, updated = $at")
    };
    let sql = format!(
        "UPDATE task SET {mutation} WHERE project = $project \
         AND record::id(id) = $key AND version = $version \
         RETURN *, record::id(id) AS `key`"
    );
    let row = select_tx(tx, &sql, Value::Object(vars))
        .await?
        .into_iter()
        .next();
    let Some(row) = row else {
        let current = current_version(tx, project, &task.key).await?;
        return Err(match current {
            Some(current) => TaskError::Conflict { current }.into(),
            None => hidden(&task.short).into(),
        });
    };
    written_task(row)
}

async fn current_version(
    tx: &Transaction<Any>,
    project: &str,
    key: &str,
) -> Result<Option<u64>, Refusal> {
    let sql = "SELECT version FROM task WHERE project = $project \
               AND record::id(id) = $key LIMIT 1";
    Ok(
        select_tx(tx, sql, json!({ "project": project, "key": key }))
            .await?
            .first()
            .and_then(|row| row.get("version"))
            .and_then(Value::as_u64),
    )
}

fn written_task(row: Value) -> Result<(Task, String), Refusal> {
    let key = text(&row, "key")?;
    Ok((task_from_row(row)?, key))
}

/// Append one history entry and return its record key, for `TaskEvent::id`.
async fn append_event(
    tx: &Transaction<Any>,
    task_key: &str,
    at: i64,
    actor: &str,
    kind: EventKind,
    body: &str,
    data: Option<Value>,
) -> Result<String, Refusal> {
    let mut vars = json!({
        "task": task_key,
        "at": at,
        "actor": actor,
        "kind": kind.as_str(),
        "body": body,
    });
    let sql = format!(
        "CREATE task_event SET task = type::record('task', $task), at = $at, \
         actor = $actor, kind = $kind, body = $body{} \
         RETURN record::id(id) AS `key`",
        data.as_ref().map_or_default(|_| ", data = $data")
    );
    if let Some(data) = data {
        vars["data"] = data;
    }
    let row = select_tx(tx, &sql, vars)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| {
            TaskError::Store("the store created no task event".into())
        })?;
    Ok(text(&row, "key")?)
}

fn task_event_from_row(mut row: Value) -> Result<TaskEvent, TaskError> {
    let object = row
        .as_object_mut()
        .ok_or_else(|| unreadable("not an object"))?;
    let key = object
        .remove("key")
        .ok_or_else(|| unreadable("no task event id"))?;
    object.insert("id".into(), key);
    serde_json::from_value(row).map_err(unreadable)
}

/// Whether a concurrent insert won the relation's unique index.
fn is_duplicate_link(error: &surrealdb::Error) -> bool {
    let text = error.to_string();
    text.contains("Database index `task_link_by_in_out_kind`")
        && text.contains("already contains")
}

/// The `CREATE` of a task. Optional strings are set only when present, so an
/// absent value stays `NONE` instead of becoming `NULL`.
fn task_statement(new: &NewTask) -> String {
    format!(
        "CREATE task SET short = $short, project = $project, slug = $slug, \
         title = $title, kind = $kind, status = 'draft', priority = $priority, risk = $risk, \
         labels = $labels{}{}, scope = $scope, body = $body, \
         created = $at, updated = $at, version = 1",
        set("parent", new.parent.as_deref()),
        set("source", new.source.as_deref()),
    )
}

/// `, name = $name` when the value is set; nothing otherwise.
fn set(name: &str, value: Option<&str>) -> String {
    value.map_or_default(|_| format!(", {name} = ${name}"))
}

/// A stored row as an API task: the record key is internal, and `short` is
/// the public `id`.
fn task_from_row(mut row: Value) -> Result<Task, TaskError> {
    let object = row
        .as_object_mut()
        .ok_or_else(|| unreadable("not an object"))?;
    object.remove("key");
    object.remove("id");
    let short = object
        .remove("short")
        .ok_or_else(|| unreadable("no short task id"))?;
    object.insert("id".into(), short);
    for field in ["goal", "plan", "acceptance", "review", "summary"] {
        object.insert(field.into(), Value::String(String::new()));
    }
    serde_json::from_value(row).map_err(unreadable)
}

fn from_row<T: DeserializeOwned>(row: Value) -> Result<T, TaskError> {
    serde_json::from_value(row).map_err(unreadable)
}

fn text(row: &Value, field: &str) -> Result<String, TaskError> {
    row.get(field)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| unreadable(format!("no string `{field}`")))
}

fn unreadable(error: impl std::fmt::Display) -> TaskError {
    TaskError::Store(format!("an unreadable row came from the store: {error}"))
}

/// Whether the store refused the project-scoped unique index. Other index
/// failures are real store errors, not reasons to draw another id.
fn is_taken(refusal: &Refusal) -> bool {
    let WriteError::Store(error) = refusal else {
        return false;
    };
    let text = error.to_string();
    text.contains("Database index `task_by_project_short`")
        && text.contains("already contains")
}

/// Run a statement whose rows nobody reads; a failed statement is an error.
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

/// Run one statement on the client and return its rows.
async fn select_client(
    db: &Surreal<Any>,
    sql: &str,
    vars: Value,
) -> Result<Vec<Value>, surrealdb::Error> {
    let mut response = db.query(sql).bind(vars).await?.check()?;
    response.take(0)
}

/// Commit when every statement succeeded; otherwise roll back and return
/// the refusal.
async fn finish<T>(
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
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};
    use specdev_api::pipeline::{self, Position};
    use specdev_api::task::{
        ApproveRequest, CommentRequest, Conflict, EventKind, FilesReply, Kind,
        LinkKind, LinkRequest, ListQuery, MAX_BODY, MAX_COMMENT, MAX_FILE_PATH,
        MAX_FILES, MAX_TITLE, MoveRequest, NewTask, Priority, Risk, ScopeRequest,
        SetIntent, SetRequest, Stage, Status, TaskPatch, valid_task_id,
    };
    use surrealdb::Surreal;

    use super::*;
    use crate::task::is_open;
    use crate::testkit::scenario;

    /// A task repository on a fresh SurrealDB in memory with the real
    /// schema. The client comes back for assertions and test-only writes.
    async fn tasks() -> (SurrealTasks, Surreal<Any>) {
        let db = crate::testkit::memory_db(crate::testkit::TASK_SCHEMA).await;
        (SurrealTasks::on(db.clone()), db)
    }

    /// Task ids handed out in a fixed order, so a test can force a collision.
    #[derive(Default)]
    struct Scripted(Mutex<VecDeque<String>>);

    impl Ids for Scripted {
        fn next(&self, _kind: char) -> String {
            self.0.lock().unwrap().pop_front().expect("a scripted id")
        }
    }

    fn scripted(tasks: SurrealTasks, ids: &[&str]) -> SurrealTasks {
        tasks.with_ids(Box::new(Scripted(Mutex::new(
            ids.iter().map(|id| format!("t{id}")).collect(),
        ))))
    }

    /// Rows of one statement, run straight on the test database.
    async fn rows(db: &Surreal<Any>, sql: &str) -> Vec<Value> {
        let mut response = db.query(sql).await.unwrap().check().unwrap();
        response.take(0).unwrap()
    }

    /// How many records `table` holds.
    async fn count(db: &Surreal<Any>, table: &str) -> u64 {
        rows(db, &format!("SELECT count() FROM {table} GROUP ALL"))
            .await
            .first()
            .and_then(|row| row.get("count"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    fn empty_query() -> ListQuery {
        ListQuery {
            status: None,
            kind: None,
            priority: None,
            label: None,
            assignee: None,
            updated_since: None,
        }
    }

    #[test]
    fn twenty_concurrent_comments_on_one_task_all_commit_their_events() {
        scenario(async {
            let (repo, db) = tasks().await;
            let created = repo
                .create("project", "orch", new("Concurrent"))
                .await
                .unwrap();
            let repo = Arc::new(repo);
            let mut writes = Vec::new();
            for number in 0..20 {
                let repo = repo.clone();
                let task = created.id.clone();
                writes.push(tokio::spawn(async move {
                    repo.comment(
                        "project",
                        "worker-1",
                        &task,
                        CommentRequest {
                            kind: EventKind::Comment,
                            body: format!("comment {number}"),
                        },
                    )
                    .await
                    .unwrap()
                }));
            }
            let mut comments = Vec::new();
            for write in writes {
                comments.push(write.await.unwrap());
            }
            assert_eq!(comments.len(), 20);
            let unique: std::collections::HashSet<_> =
                comments.iter().map(|event| event.id.as_str()).collect();
            assert_eq!(unique.len(), 20);

            let events = repo.events("project", "orch", &created.id).await.unwrap();
            assert_eq!(events.len(), 21, "the creation event and twenty comments");
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.kind == EventKind::Comment)
                    .count(),
                20
            );
            assert_eq!(count(&db, "task_event").await, 21);
        });
    }

    fn new(title: &str) -> NewTask {
        NewTask {
            title: title.into(),
            slug: format!("task-{}", title.to_lowercase().replace(' ', "-")),
            kind: Kind::Feature,
            priority: Priority::P2,
            risk: Risk::Safe,
            labels: Vec::new(),
            parent: None,
            source: None,
            scope: Vec::new(),
            body: "# Body\n".into(),
            goal: "legacy goal".into(),
            plan: "legacy plan".into(),
            acceptance: "legacy acceptance".into(),
        }
    }

    fn empty_patch() -> TaskPatch {
        TaskPatch {
            slug: None,
            title: None,
            kind: None,
            priority: None,
            risk: None,
            grade: None,
            labels: None,
            assignee: None,
            parent: None,
            source: None,
            scope: None,
            body: None,
            goal: None,
            plan: None,
            acceptance: None,
            review: None,
            summary: None,
        }
    }

    fn set_request(version: u64, patch: TaskPatch) -> SetRequest {
        SetRequest {
            version,
            patch,
            intent: None,
        }
    }

    fn move_to(version: u64, status: Status, stage: Option<Stage>) -> MoveRequest {
        MoveRequest {
            version,
            status,
            stage,
            reason: None,
            max_attempts: None,
            baseline: None,
            max_in_progress: None,
            overlap_reason: None,
        }
    }

    /// Put a test record at a pipeline position without spending moves getting
    /// there. Status and stage literals come only from the closed API enums.
    async fn seed_position(
        db: &Surreal<Any>,
        project: &str,
        id: &str,
        at: Position,
        approved: bool,
    ) {
        let stage = at.stage.map_or_else(
            || "NONE".to_string(),
            |stage| format!("'{}'", stage.as_str()),
        );
        let blocked_reason = if at.status == Status::Blocked {
            "$blocked_reason"
        } else {
            "NONE"
        };
        let sql = format!(
            "UPDATE task SET status = '{}', stage = {stage}, \
             approved = $approved, blocked_reason = {blocked_reason} \
             WHERE project = $project AND short = $short",
            at.status.as_str()
        );
        db.query(sql)
            .bind(json!({
                "project": project,
                "short": id,
                "approved": approved,
                "blocked_reason": "seeded block",
            }))
            .await
            .unwrap()
            .check()
            .unwrap();
    }

    async fn start_task(
        repo: &SurrealTasks,
        db: &Surreal<Any>,
        project: &str,
        title: &str,
    ) -> Task {
        let ready = ready_task(repo, db, project, title).await;
        repo.transition(
            project,
            "orch",
            &ready.id,
            move_to(ready.version, Status::InProgress, Some(Stage::Implement)),
        )
        .await
        .unwrap()
    }

    /// A task created by `orch` and moved straight to `ready`: approved,
    /// unowned, with no files.
    async fn ready_task(
        repo: &SurrealTasks,
        db: &Surreal<Any>,
        project: &str,
        title: &str,
    ) -> Task {
        let created = repo.create(project, "orch", new(title)).await.unwrap();
        seed_position(
            db,
            project,
            &created.id,
            Position {
                status: Status::Draft,
                stage: None,
            },
            true,
        )
        .await;
        repo.transition(
            project,
            "orch",
            &created.id,
            move_to(created.version, Status::Ready, None),
        )
        .await
        .unwrap()
    }

    /// A request to start `ready` under `max` tasks in progress (0 or
    /// absent: unlimited), giving `reason` for overlaps when there is one.
    fn start_request(
        ready: &Task,
        max: Option<u32>,
        reason: Option<&str>,
    ) -> MoveRequest {
        MoveRequest {
            max_in_progress: max,
            overlap_reason: reason.map(str::to_string),
            ..move_to(ready.version, Status::InProgress, Some(Stage::Implement))
        }
    }

    fn files(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    /// The pair of two tasks with its shared files, `a` the lower short id.
    fn pair(a: &Task, b: &Task, paths: &[&str]) -> Conflict {
        let (a, b) = if a.id < b.id {
            (&a.id, &b.id)
        } else {
            (&b.id, &a.id)
        };
        Conflict {
            a: a.clone(),
            b: b.clone(),
            paths: files(paths),
        }
    }

    /// The kinds of a task's events, oldest first.
    async fn kinds(repo: &SurrealTasks, project: &str, id: &str) -> Vec<EventKind> {
        repo.events(project, "orch", id)
            .await
            .unwrap()
            .iter()
            .map(|event| event.kind)
            .collect()
    }

    /// How many rows `file` and `touches` hold.
    async fn graph(db: &Surreal<Any>) -> (u64, u64) {
        (count(db, "file").await, count(db, "touches").await)
    }

    fn pos(value: &str) -> Position {
        value.parse().unwrap()
    }

    fn ids(tasks: &[Task]) -> Vec<&str> {
        tasks.iter().map(|task| task.id.as_str()).collect()
    }

    #[test]
    fn create_then_get_returns_the_task_and_its_created_event() {
        scenario(async {
            let (repo, db) = tasks().await;
            let created = repo
                .create(
                    "project",
                    "worker-1",
                    NewTask {
                        title: "Store tasks".into(),
                        slug: "store-tasks".into(),
                        kind: Kind::Feature,
                        priority: Priority::P1,
                        risk: Risk::NeedsApproval,
                        labels: vec!["api".into(), "task-store".into()],
                        parent: Some("a234".into()),
                        source: Some("specs/tracks/task-store.md".into()),
                        scope: vec!["crates/server".into()],
                        body: "# Store tasks\n".into(),
                        goal: "One repository.".into(),
                        plan: "Copy the mailbox patterns.".into(),
                        acceptance: "The scenarios pass.".into(),
                    },
                )
                .await
                .unwrap();
            assert!(valid_task_id(&created.id), "{}", created.id);
            assert_eq!(created.project, "project");
            assert_eq!(created.slug.as_deref(), Some("store-tasks"));
            assert_eq!(created.status, Status::Draft);
            assert_eq!(created.version, 1);
            assert_eq!(created.created, created.updated);
            assert_eq!(created.body, "# Store tasks\n");
            assert!(created.goal.is_empty());
            assert!(created.plan.is_empty());
            assert!(created.acceptance.is_empty());
            assert!(created.review.is_empty());
            assert!(created.summary.is_empty());

            let view = repo.get("project", &created.id, None).await.unwrap();
            assert_eq!(
                view.task,
                serde_json::to_value(&created)
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .clone()
            );
            assert!(view.links.is_empty());
            assert_eq!(
                rows(
                    &db,
                    "SELECT task.short AS short, at, actor, kind, body \
                     FROM task_event",
                )
                .await,
                [json!({
                    "short": created.id,
                    "at": created.created,
                    "actor": "worker-1",
                    "kind": "created",
                    "body": ""
                })]
            );
            assert_eq!(
                rows(
                    &db,
                    "SELECT short, version FROM task WHERE project = 'project'",
                )
                .await,
                [json!({"short": created.id, "version": 1})]
            );
        });
    }

    #[test]
    fn slugs_are_project_scoped_and_duplicates_name_the_holder() {
        scenario(async {
            let (repo, _db) = tasks().await;
            let first = repo.create("project", "orch", new("First")).await.unwrap();
            let duplicate = repo
                .create(
                    "project",
                    "orch",
                    NewTask {
                        slug: first.slug.clone().unwrap(),
                        ..new("Duplicate")
                    },
                )
                .await
                .unwrap_err();
            assert!(matches!(duplicate, TaskError::Invalid(_)), "{duplicate}");
            assert!(duplicate.to_string().contains(&first.id), "{duplicate}");

            let second =
                repo.create("project", "orch", new("Second")).await.unwrap();
            let duplicate = repo
                .update_fields(
                    "project",
                    "orch",
                    &second.id,
                    set_request(
                        second.version,
                        TaskPatch {
                            slug: first.slug.clone(),
                            ..empty_patch()
                        },
                    ),
                )
                .await
                .unwrap_err();
            assert!(matches!(duplicate, TaskError::Invalid(_)), "{duplicate}");
            assert!(duplicate.to_string().contains(&first.id), "{duplicate}");

            let other = repo
                .create(
                    "other",
                    "orch",
                    NewTask {
                        slug: first.slug.clone().unwrap(),
                        ..new("Other")
                    },
                )
                .await
                .unwrap();
            assert_eq!(other.slug, first.slug);
        });
    }

    #[test]
    fn missing_and_bad_slugs_are_refused_before_a_write() {
        scenario(async {
            let (repo, db) = tasks().await;
            let long = "a".repeat(41);
            for slug in ["", "abcd", "Uppercase", "-leading", "trailing-", &long] {
                let error = repo
                    .create(
                        "project",
                        "orch",
                        NewTask {
                            slug: slug.into(),
                            ..new("Bad slug")
                        },
                    )
                    .await
                    .unwrap_err();
                assert!(matches!(error, TaskError::Invalid(_)), "{error}");
            }
            assert_eq!(count(&db, "task").await, 0);
            assert_eq!(count(&db, "task_event").await, 0);
        });
    }

    #[test]
    fn get_set_and_move_resolve_a_slug() {
        scenario(async {
            let (repo, _db) = tasks().await;
            let created = repo
                .create(
                    "project",
                    "orch",
                    NewTask {
                        slug: "sync-pi-store".into(),
                        ..new("Synchronize the store")
                    },
                )
                .await
                .unwrap();
            let view = repo.get("project", "sync-pi-store", None).await.unwrap();
            assert_eq!(view.task["id"], created.id);
            assert_eq!(view.task["slug"], "sync-pi-store");

            let set = repo
                .update_fields(
                    "project",
                    "orch",
                    "sync-pi-store",
                    set_request(
                        created.version,
                        TaskPatch {
                            title: Some("Synchronize the task store".into()),
                            ..empty_patch()
                        },
                    ),
                )
                .await
                .unwrap();
            assert_eq!(set.slug.as_deref(), Some("sync-pi-store"));

            repo.approve(
                "project",
                "orch",
                "sync-pi-store",
                ApproveRequest {
                    version: set.version,
                },
            )
            .await
            .unwrap();
            let moved = repo
                .transition(
                    "project",
                    "orch",
                    "sync-pi-store",
                    move_to(set.version + 1, Status::Ready, None),
                )
                .await
                .unwrap();
            assert_eq!(moved.status, Status::Ready);
            assert_eq!(moved.slug.as_deref(), Some("sync-pi-store"));
        });
    }

    #[test]
    fn old_rows_without_slugs_read_write_and_can_gain_one() {
        scenario(async {
            let (repo, db) = tasks().await;
            let first = repo.create("project", "orch", new("First")).await.unwrap();
            let second =
                repo.create("project", "orch", new("Second")).await.unwrap();
            // The unique project/slug index must allow many legacy NONE values.
            db.query("UPDATE task SET slug = NONE WHERE project = $project")
                .bind(json!({ "project": "project" }))
                .await
                .unwrap()
                .check()
                .unwrap();

            let view = repo.get("project", &first.id, None).await.unwrap();
            assert!(view.task.get("slug").is_none());
            let written = repo
                .update_fields(
                    "project",
                    "orch",
                    &first.id,
                    set_request(
                        first.version,
                        TaskPatch {
                            title: Some("Old task".into()),
                            ..empty_patch()
                        },
                    ),
                )
                .await
                .unwrap();
            assert!(written.slug.is_none());

            let slugged = repo
                .update_fields(
                    "project",
                    "orch",
                    &first.id,
                    set_request(
                        written.version,
                        TaskPatch {
                            slug: Some("legacy-task".into()),
                            ..empty_patch()
                        },
                    ),
                )
                .await
                .unwrap();
            assert_eq!(slugged.slug.as_deref(), Some("legacy-task"));
            let view = repo.get("project", "legacy-task", None).await.unwrap();
            assert_eq!(view.task["id"], first.id);
            assert_eq!(view.task["slug"], "legacy-task");

            let untouched = repo.get("project", &second.id, None).await.unwrap();
            assert!(untouched.task.get("slug").is_none());
        });
    }

    #[test]
    fn list_orders_by_update_and_applies_every_filter() {
        scenario(async {
            let (repo, db) = tasks().await;
            let mut bug = new("Bug");
            bug.kind = Kind::Bug;
            bug.priority = Priority::P0;
            bug.labels = vec!["api".into()];
            let bug = repo.create("project", "orch", bug).await.unwrap();
            let mut feature = new("Feature");
            feature.priority = Priority::P3;
            feature.labels = vec!["cli".into()];
            let feature = repo.create("project", "orch", feature).await.unwrap();

            // Creation always makes a draft and has no assignee; move one
            // record directly so those filters have two values to distinguish.
            db.query(
                "UPDATE task SET status = 'ready', assignee = 'worker-1' \
                 WHERE short = $short",
            )
            .bind(json!({ "short": bug.id }))
            .await
            .unwrap()
            .check()
            .unwrap();
            db.query("UPDATE task SET assignee = 'worker-2' WHERE short = $short")
                .bind(json!({ "short": feature.id }))
                .await
                .unwrap()
                .check()
                .unwrap();
            let ready = Task {
                status: Status::Ready,
                assignee: Some("worker-1".into()),
                ..bug.clone()
            };

            assert_eq!(
                ids(&repo.list("project", empty_query()).await.unwrap()),
                [feature.id.as_str(), bug.id.as_str()]
            );
            for (query, expected) in [
                (
                    ListQuery {
                        status: Some(Status::Ready),
                        ..empty_query()
                    },
                    bug.id.as_str(),
                ),
                (
                    ListQuery {
                        status: Some(Status::Draft),
                        ..empty_query()
                    },
                    feature.id.as_str(),
                ),
                (
                    ListQuery {
                        kind: Some(Kind::Bug),
                        ..empty_query()
                    },
                    bug.id.as_str(),
                ),
                (
                    ListQuery {
                        kind: Some(Kind::Feature),
                        ..empty_query()
                    },
                    feature.id.as_str(),
                ),
                (
                    ListQuery {
                        priority: Some(Priority::P0),
                        ..empty_query()
                    },
                    bug.id.as_str(),
                ),
                (
                    ListQuery {
                        priority: Some(Priority::P3),
                        ..empty_query()
                    },
                    feature.id.as_str(),
                ),
                (
                    ListQuery {
                        label: Some("api".into()),
                        ..empty_query()
                    },
                    bug.id.as_str(),
                ),
                (
                    ListQuery {
                        label: Some("cli".into()),
                        ..empty_query()
                    },
                    feature.id.as_str(),
                ),
                (
                    ListQuery {
                        assignee: Some("worker-1".into()),
                        ..empty_query()
                    },
                    bug.id.as_str(),
                ),
                (
                    ListQuery {
                        assignee: Some("worker-2".into()),
                        ..empty_query()
                    },
                    feature.id.as_str(),
                ),
            ] {
                assert_eq!(
                    ids(&repo.list("project", query).await.unwrap()),
                    [expected],
                    "filter did not select {expected}"
                );
            }
            assert_eq!(
                repo.list(
                    "project",
                    ListQuery {
                        status: Some(Status::Ready),
                        kind: Some(Kind::Bug),
                        priority: Some(Priority::P0),
                        label: Some("api".into()),
                        assignee: Some("worker-1".into()),
                        ..empty_query()
                    },
                )
                .await
                .unwrap(),
                [ready]
            );
            assert!(
                repo.list(
                    "project",
                    ListQuery {
                        label: Some("missing".into()),
                        ..empty_query()
                    }
                )
                .await
                .unwrap()
                .is_empty()
            );
        });
    }

    #[test]
    fn updated_since_is_strictly_newer() {
        scenario(async {
            let (repo, _) = tasks().await;
            let first = repo.create("project", "orch", new("First")).await.unwrap();
            let second =
                repo.create("project", "orch", new("Second")).await.unwrap();
            assert!(second.updated > first.updated);
            assert_eq!(
                ids(&repo
                    .list(
                        "project",
                        ListQuery {
                            updated_since: Some(first.updated),
                            ..empty_query()
                        },
                    )
                    .await
                    .unwrap()),
                [second.id.as_str()]
            );
            assert!(
                repo.list(
                    "project",
                    ListQuery {
                        updated_since: Some(second.updated),
                        ..empty_query()
                    },
                )
                .await
                .unwrap()
                .is_empty()
            );
        });
    }

    #[test]
    fn get_can_project_api_fields() {
        scenario(async {
            let (repo, _) = tasks().await;
            let created = repo
                .create("project", "orch", new("Projected"))
                .await
                .unwrap();
            let fields =
                vec!["id".to_string(), "title".to_string(), "labels".to_string()];
            let view = repo
                .get("project", &created.id, Some(&fields))
                .await
                .unwrap();
            assert_eq!(
                view.task,
                json!({"id": created.id, "title": "Projected", "labels": []})
                    .as_object()
                    .unwrap()
                    .clone()
            );
            assert!(view.links.is_empty());
            assert!(matches!(
                repo.get("project", &created.id, Some(&["short".into()]))
                    .await,
                Err(TaskError::Invalid(_))
            ));
        });
    }

    #[test]
    fn unknown_ids_and_other_projects_are_not_found() {
        scenario(async {
            let (repo, _) = tasks().await;
            let created = repo
                .create("project", "orch", new("Private"))
                .await
                .unwrap();
            for id in ["zzzz", "bad"] {
                assert!(matches!(
                    repo.get("project", id, None).await,
                    Err(TaskError::NotFound(_))
                ));
                assert!(matches!(
                    repo.approve(
                        "project",
                        "orch",
                        id,
                        ApproveRequest {
                            version: created.version,
                        },
                    )
                    .await,
                    Err(TaskError::NotFound(_))
                ));
                assert!(matches!(
                    repo.change_scope(
                        "project",
                        "orch",
                        id,
                        ScopeRequest {
                            version: created.version,
                            add: vec!["src".into()],
                            remove: Vec::new(),
                            reason: "a new boundary".into(),
                        },
                    )
                    .await,
                    Err(TaskError::NotFound(_))
                ));
            }
            assert!(matches!(
                repo.get("other", &created.id, None).await,
                Err(TaskError::NotFound(_))
            ));
            assert!(matches!(
                repo.approve(
                    "other",
                    "orch",
                    &created.id,
                    ApproveRequest {
                        version: created.version,
                    },
                )
                .await,
                Err(TaskError::NotFound(_))
            ));
            assert!(matches!(
                repo.change_scope(
                    "other",
                    "orch",
                    &created.id,
                    ScopeRequest {
                        version: created.version,
                        add: vec!["src".into()],
                        remove: Vec::new(),
                        reason: "a new boundary".into(),
                    },
                )
                .await,
                Err(TaskError::NotFound(_))
            ));
            assert!(repo.list("other", empty_query()).await.unwrap().is_empty());
        });
    }

    #[test]
    fn invalid_input_is_refused_before_anything_is_written() {
        scenario(async {
            let (repo, db) = tasks().await;
            for invalid in [
                NewTask {
                    title: String::new(),
                    ..new("")
                },
                NewTask {
                    title: "é".repeat(MAX_TITLE + 1),
                    ..new("Too long")
                },
                NewTask {
                    body: "é".repeat(MAX_BODY + 1),
                    ..new("Long body")
                },
                NewTask {
                    labels: vec!["Bad Label".into()],
                    ..new("Bad label")
                },
                NewTask {
                    parent: Some("a238".into()),
                    ..new("Bad parent")
                },
            ] {
                assert!(matches!(
                    repo.create("project", "orch", invalid).await,
                    Err(TaskError::Invalid(_))
                ));
            }
            assert!(matches!(
                repo.create("project", "Bad Actor", new("Bad actor")).await,
                Err(TaskError::Invalid(_))
            ));
            assert!(matches!(
                repo.list(
                    "project",
                    ListQuery {
                        label: Some("Bad Label".into()),
                        ..empty_query()
                    },
                )
                .await,
                Err(TaskError::Invalid(_))
            ));
            assert_eq!(
                (count(&db, "task").await, count(&db, "task_event").await),
                (0, 0)
            );
        });
    }

    #[test]
    fn a_taken_project_id_is_retried_without_partial_history() {
        scenario(async {
            let (repo, db) = tasks().await;
            let repo = scripted(repo, &["a234", "a234", "b234"]);
            let first = repo.create("project", "orch", new("First")).await.unwrap();
            let second =
                repo.create("project", "orch", new("Second")).await.unwrap();
            assert_eq!((first.id.as_str(), second.id.as_str()), ("a234", "b234"));
            assert_eq!(
                (count(&db, "task").await, count(&db, "task_event").await),
                (2, 2)
            );

            // The unique index is project-scoped: another project may use
            // the same short id, under a different internal record key.
            let other = scripted(SurrealTasks::on(db.clone()), &["a234"]);
            let same_short =
                other.create("other", "orch", new("Other")).await.unwrap();
            assert_eq!(same_short.id, "a234");
            assert_eq!(
                ids(&repo.list("other", empty_query()).await.unwrap()),
                ["a234"]
            );
            assert_eq!(count(&db, "task").await, 3);
        });
    }

    #[test]
    fn get_returns_directed_links_inside_the_project() {
        scenario(async {
            let (repo, db) = tasks().await;
            let from = repo.create("project", "orch", new("From")).await.unwrap();
            let to = repo.create("project", "orch", new("To")).await.unwrap();
            let keys = rows(
                &db,
                "SELECT short, record::id(id) AS key FROM task ORDER BY short ASC",
            )
            .await;
            db.query(
                "LET $from = type::record('task', $from_key); \
                 LET $to = type::record('task', $to_key); \
                 RELATE $from->task_link->$to SET kind = $kind",
            )
            .bind(json!({
                "from_key": keys.iter().find(|row| row["short"] == from.id).unwrap()["key"],
                "to_key": keys.iter().find(|row| row["short"] == to.id).unwrap()["key"],
                "kind": "relates"
            }))
            .await
            .unwrap()
            .check()
            .unwrap();
            let view = repo.get("project", &from.id, None).await.unwrap();
            assert_eq!(
                view.links,
                [Link {
                    from: from.id,
                    to: to.id.clone(),
                    kind: LinkKind::Relates,
                }]
            );
            assert_eq!(
                repo.get("project", &to.id, None).await.unwrap().links,
                view.links
            );
        });
    }

    #[test]
    fn set_records_intent_and_only_changed_metadata() {
        scenario(async {
            let (repo, _) = tasks().await;
            let created =
                repo.create("project", "orch", new("Before")).await.unwrap();
            let updated = repo
                .update_fields(
                    "project",
                    "orch",
                    &created.id,
                    set_request(
                        created.version,
                        TaskPatch {
                            priority: Some(Priority::P1),
                            title: Some(created.title),
                            ..empty_patch()
                        },
                    ),
                )
                .await
                .unwrap();
            let intent = SetIntent::Tick {
                section: "Acceptance".into(),
                index: 1,
                text: "Tests pass".into(),
                checked: true,
            };
            repo.update_fields(
                "project",
                "orch",
                &created.id,
                SetRequest {
                    version: updated.version,
                    patch: TaskPatch {
                        body: Some("## Acceptance\n\n- [x] Tests pass\n".into()),
                        ..empty_patch()
                    },
                    intent: Some(intent.clone()),
                },
            )
            .await
            .unwrap();
            let events = repo.events("project", "orch", &created.id).await.unwrap();
            assert_eq!(
                events[1].data,
                json!({
                    "fields": ["title", "priority"],
                    "changes": {"priority": {"from": "p2", "to": "p1"}}
                })
            );
            assert_eq!(
                events[2].data,
                json!({"fields": ["body"], "intent": intent})
            );
        });
    }

    #[test]
    fn delete_closed_tasks_removes_history_and_links_in_both_directions() {
        scenario(async {
            for status in [Status::Done, Status::Dropped] {
                let (repo, db) = tasks().await;
                let closed =
                    repo.create("project", "orch", new("Closed")).await.unwrap();
                let other =
                    repo.create("project", "orch", new("Other")).await.unwrap();
                for (from, to) in [(&closed, &other), (&other, &closed)] {
                    repo.link(
                        "project",
                        "orch",
                        &from.id,
                        LinkRequest {
                            version: from.version,
                            to: to.id.clone(),
                            kind: LinkKind::Relates,
                            remove: false,
                        },
                    )
                    .await
                    .unwrap();
                }
                db.query("UPDATE task SET status = $status WHERE short = $short")
                    .bind(json!({"status": status, "short": closed.id}))
                    .await
                    .unwrap()
                    .check()
                    .unwrap();
                assert_eq!(count(&db, "task_event").await, 4);
                assert_eq!(count(&db, "task_link").await, 2);
                assert!(matches!(
                    repo.delete("project", "orch", "task-closed", closed.version)
                        .await,
                    Err(TaskError::Conflict { current: 2 })
                ));
                assert_eq!(count(&db, "task").await, 2);
                assert_eq!(count(&db, "task_event").await, 4);
                assert_eq!(count(&db, "task_link").await, 2);
                let id = if status == Status::Done {
                    "task-closed"
                } else {
                    &closed.id
                };
                assert_eq!(
                    repo.delete("project", "orch", id, closed.version + 1)
                        .await
                        .unwrap(),
                    closed.id
                );
                assert!(matches!(
                    repo.get("project", &closed.id, None).await,
                    Err(TaskError::NotFound(_))
                ));
                assert!(
                    repo.get("project", &other.id, None)
                        .await
                        .unwrap()
                        .links
                        .is_empty()
                );
                assert_eq!(count(&db, "task_event").await, 2);
                assert_eq!(count(&db, "task_link").await, 0);
            }
        });
    }

    #[test]
    fn delete_refuses_an_open_task() {
        scenario(async {
            let (repo, db) = tasks().await;
            let open = repo.create("project", "orch", new("Open")).await.unwrap();
            let error = repo
                .delete("project", "orch", &open.id, open.version)
                .await
                .unwrap_err();
            assert!(matches!(error, TaskError::NotClosed(_)));
            assert!(error.to_string().contains("is draft; only done or dropped"));
            assert_eq!(
                repo.get("project", &open.id, None).await.unwrap().task["version"],
                open.version
            );
            assert_eq!(count(&db, "task_event").await, 1);
        });
    }

    #[test]
    fn set_bumps_version_records_fields_and_rejects_a_stale_version() {
        scenario(async {
            let (repo, db) = tasks().await;
            let created =
                repo.create("project", "orch", new("Before")).await.unwrap();
            let patch = TaskPatch {
                title: Some("After".into()),
                labels: Some(vec!["api".into()]),
                assignee: Some("worker-1".into()),
                grade: Some("M".into()),
                body: Some("# After\n".into()),
                ..empty_patch()
            };
            let updated = repo
                .update_fields(
                    "project",
                    "worker-1",
                    &created.id,
                    set_request(created.version, patch.clone()),
                )
                .await
                .unwrap();
            assert_eq!(updated.version, 2);
            assert!(updated.updated > created.updated);
            assert_eq!(updated.title, "After");
            assert_eq!(updated.labels, ["api"]);
            assert_eq!(updated.assignee.as_deref(), Some("worker-1"));
            assert_eq!(updated.grade.as_deref(), Some("M"));
            assert_eq!(updated.body, "# After\n");
            assert!(updated.goal.is_empty());
            assert_eq!(updated.status, created.status);

            let events = repo.events("project", "orch", &created.id).await.unwrap();
            assert_eq!(events.len(), 2);
            assert_eq!(events[1].kind, EventKind::Set);
            assert_eq!(events[1].actor, "worker-1");
            assert_eq!(
                events[1].data,
                json!({
                    "fields": ["title", "grade", "labels", "assignee", "body"],
                    "changes": {
                        "title": {"from": "Before", "to": "After"},
                        "grade": {"from": null, "to": "M"},
                        "labels": {"from": [], "to": ["api"]},
                        "assignee": {"from": null, "to": "worker-1"}
                    }
                })
            );
            assert!(matches!(
                repo.update_fields(
                    "project",
                    "orch",
                    &created.id,
                    set_request(created.version, patch),
                )
                .await,
                Err(TaskError::Conflict { current: 2 })
            ));
            assert!(matches!(
                repo.update_fields(
                    "project",
                    "orch",
                    &created.id,
                    set_request(updated.version, empty_patch()),
                )
                .await,
                Err(TaskError::Invalid(_))
            ));
            for patch in [
                TaskPatch {
                    title: Some(String::new()),
                    ..empty_patch()
                },
                TaskPatch {
                    title: Some("x".repeat(MAX_TITLE + 1)),
                    ..empty_patch()
                },
                TaskPatch {
                    labels: Some(vec!["Bad Label".into()]),
                    ..empty_patch()
                },
                TaskPatch {
                    assignee: Some("Worker".into()),
                    ..empty_patch()
                },
                TaskPatch {
                    parent: Some("a238".into()),
                    ..empty_patch()
                },
                TaskPatch {
                    grade: Some("x".repeat(33)),
                    ..empty_patch()
                },
                TaskPatch {
                    body: Some("x".repeat(MAX_BODY + 1)),
                    ..empty_patch()
                },
            ] {
                assert!(matches!(
                    repo.update_fields(
                        "project",
                        "orch",
                        &created.id,
                        set_request(updated.version, patch),
                    )
                    .await,
                    Err(TaskError::Invalid(_))
                ));
            }
            assert_eq!(count(&db, "task_event").await, 2);
            assert_eq!(
                repo.get("project", &created.id, None).await.unwrap().task["version"],
                2
            );
        });
    }

    #[test]
    fn every_legal_move_and_block_or_drop_decision_is_accepted() {
        scenario(async {
            let (repo, db) = tasks().await;
            let positions = pipeline::all_positions();
            let mut edges = Vec::new();
            for from in &positions {
                for to in &positions {
                    if pipeline::is_legal(*from, *to) {
                        edges.push((*from, *to));
                    }
                }
                if is_open(from.status) {
                    edges.push((*from, pos("blocked")));
                }
                if is_open(from.status) || from.status == Status::Blocked {
                    edges.push((*from, pos("dropped")));
                }
            }

            for (index, (from, to)) in edges.into_iter().enumerate() {
                let project = format!("project-{index}");
                let mut new = new("Legal move");
                new.scope = vec!["src".into()];
                let created = repo.create(&project, "orch", new).await.unwrap();
                seed_position(&db, &project, &created.id, from, true).await;
                let mut request = move_to(created.version, to.status, to.stage);
                if matches!(to.status, Status::Blocked | Status::Dropped) {
                    request.reason = Some("because".into());
                }
                if from == pos("ready") && to == pos("in-progress/implement") {
                    request.baseline = Some(vec!["dirty.rs".into()]);
                }
                if from == pos("in-progress/verify") && to == pos("in-progress/fix")
                {
                    request.max_attempts = Some(1);
                }
                let moved = repo
                    .transition(&project, "orch", &created.id, request)
                    .await
                    .unwrap();
                assert_eq!(
                    (moved.status, moved.stage),
                    (to.status, to.stage),
                    "{from} → {to}"
                );
                assert_eq!(moved.version, created.version + 1);
                if from == pos("draft") && to == pos("ready") {
                    assert_eq!(moved.approved_scope, ["src"]);
                }
                if from == pos("ready") && to == pos("in-progress/implement") {
                    assert_eq!(moved.baseline, ["dirty.rs"]);
                }
                if from == pos("in-progress/verify") && to == pos("in-progress/fix")
                {
                    assert_eq!(moved.attempts, 1);
                }
                if from.status == Status::Blocked {
                    assert!(moved.blocked_reason.is_none(), "{from} → {to}");
                }
                // A start (ready → in progress) also makes the actor the
                // owner of a task that had none, and says so after the move.
                // Coming back from approval or resuming is no start.
                let starting =
                    from == pos("ready") && to.status == Status::InProgress;
                assert_eq!(
                    moved.assignee.as_deref(),
                    starting.then_some("orch"),
                    "{from} → {to}"
                );
                let events =
                    repo.events(&project, "orch", &created.id).await.unwrap();
                let expected = match to.status {
                    Status::Done => EventKind::Accepted,
                    Status::Blocked => EventKind::Blocked,
                    Status::Dropped => EventKind::Dropped,
                    _ => EventKind::Transition,
                };
                let mut kinds = vec![EventKind::Created, expected];
                if starting {
                    kinds.push(EventKind::Owner);
                }
                assert_eq!(
                    events.iter().map(|event| event.kind).collect::<Vec<_>>(),
                    kinds,
                    "{from} → {to}"
                );
                let event = &events[1];
                match to.status {
                    Status::Done => {
                        assert_eq!(event.kind, EventKind::Accepted);
                        assert!(event.body.is_empty());
                        assert_eq!(event.data, json!({"from": from.to_string()}));
                    }
                    Status::Blocked => {
                        assert_eq!(event.kind, EventKind::Blocked);
                        assert_eq!(event.body, "because");
                    }
                    Status::Dropped => {
                        assert_eq!(event.kind, EventKind::Dropped);
                        assert_eq!(event.body, "because");
                    }
                    _ => {
                        assert_eq!(event.kind, EventKind::Transition);
                        assert_eq!(event.data["from"], from.to_string());
                        assert_eq!(event.data["to"], to.to_string());
                        if from == pos("in-progress/verify")
                            && to == pos("in-progress/fix")
                        {
                            assert_eq!(event.data["attempts"], 1);
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn illegal_moves_are_refused_with_their_legal_targets() {
        scenario(async {
            let (repo, db) = tasks().await;
            let created = repo
                .create("project", "orch", new("Illegal"))
                .await
                .unwrap();
            seed_position(
                &db,
                "project",
                &created.id,
                pos("in-progress/verify"),
                true,
            )
            .await;
            let error = repo
                .transition(
                    "project",
                    "orch",
                    &created.id,
                    move_to(created.version, Status::Approval, None),
                )
                .await
                .unwrap_err();
            let message = error.to_string();
            for target in [
                "in-progress/review",
                "in-progress/fix",
                "blocked",
                "dropped",
            ] {
                assert!(message.contains(target), "{message}");
            }
            assert!(matches!(error, TaskError::Invalid(_)));
            let unchanged = repo.get("project", &created.id, None).await.unwrap();
            assert_eq!(unchanged.task["status"], "in-progress");
            assert_eq!(unchanged.task["version"], 1);
            assert_eq!(
                repo.events("project", "orch", &created.id)
                    .await
                    .unwrap()
                    .len(),
                1
            );
        });
    }

    /// How many tasks may be in progress at once is the caller's setting,
    /// counted per project. Absent (a CLI from before the setting) and 0
    /// both mean unlimited; past a limit the start is refused, naming the
    /// count and the limit, and nothing changes.
    #[test]
    fn the_limit_refuses_a_start_past_max_in_progress_and_absent_or_zero_is_unlimited()
     {
        scenario(async {
            let (repo, db) = tasks().await;
            for (unlimited, name) in [(None, "absent"), (Some(0), "zero")] {
                let project = format!("unlimited-{name}");
                start_task(&repo, &db, &project, "Holder").await;
                let ready = ready_task(&repo, &db, &project, "Second").await;
                let second = repo
                    .transition(
                        &project,
                        "worker-2",
                        &ready.id,
                        start_request(&ready, unlimited, None),
                    )
                    .await
                    .unwrap();
                assert_eq!(second.status, Status::InProgress, "{unlimited:?}");
            }

            // Limit 1 is the old single slot.
            start_task(&repo, &db, "limited", "Holder").await;
            let ready = ready_task(&repo, &db, "limited", "Waiting").await;
            let refused = "1 task in progress; [pipeline] max_in_progress is 1 (0 = unlimited)";
            let error = repo
                .transition(
                    "limited",
                    "orch",
                    &ready.id,
                    start_request(&ready, Some(1), None),
                )
                .await
                .unwrap_err();
            assert!(matches!(error, TaskError::Invalid(_)), "{error}");
            assert_eq!(error.to_string(), refused);
            let stored = repo.get("limited", &ready.id, None).await.unwrap();
            assert_eq!(
                (
                    stored.task["status"].clone(),
                    stored.task["version"].clone()
                ),
                (json!("ready"), json!(ready.version))
            );
            assert_eq!(kinds(&repo, "limited", &ready.id).await.len(), 2);
            // A reason for overlaps is no way past a full limit.
            let error = repo
                .transition(
                    "limited",
                    "orch",
                    &ready.id,
                    start_request(&ready, Some(1), Some("anyway")),
                )
                .await
                .unwrap_err();
            assert_eq!(error.to_string(), refused);

            // Limit 2: a second starts beside the first, a third does not,
            // and a slot given up is free again.
            start_task(&repo, &db, "two", "First").await;
            let ready = ready_task(&repo, &db, "two", "Second").await;
            let second = repo
                .transition(
                    "two",
                    "orch",
                    &ready.id,
                    start_request(&ready, Some(2), None),
                )
                .await
                .unwrap();
            let third = ready_task(&repo, &db, "two", "Third").await;
            let error = repo
                .transition(
                    "two",
                    "orch",
                    &third.id,
                    start_request(&third, Some(2), None),
                )
                .await
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                "2 tasks in progress; [pipeline] max_in_progress is 2 (0 = unlimited)"
            );
            let mut dropping = move_to(second.version, Status::Dropped, None);
            dropping.reason = Some("overtaken".into());
            repo.transition("two", "orch", &second.id, dropping)
                .await
                .unwrap();
            let started = repo
                .transition(
                    "two",
                    "orch",
                    &third.id,
                    start_request(&third, Some(2), None),
                )
                .await
                .unwrap();
            assert_eq!(started.status, Status::InProgress);

            // The limit is the project's: another project counts alone.
            let other = start_task(&repo, &db, "other", "Other project").await;
            assert_eq!(other.status, Status::InProgress);
        });
    }

    /// Two agents starting at once cannot both take the last slot, nor both
    /// start on the same files: the checks run in the transaction of the
    /// status change, under the store's one write at a time.
    #[test]
    fn two_starts_at_once_cannot_both_pass() {
        scenario(async {
            let (repo, db) = tasks().await;
            let repo = Arc::new(repo);
            start_task(&repo, &db, "slots", "Holder").await;
            let one = ready_task(&repo, &db, "slots", "One").await;
            let two = ready_task(&repo, &db, "slots", "Two").await;
            let results = start_together(&repo, "slots", &one, &two, Some(2)).await;
            assert!(
                results.iter().filter(|result| result.is_ok()).count() == 1,
                "{results:?}"
            );
            let refused =
                results.into_iter().find_map(|result| result.err()).unwrap();
            assert!(
                refused.to_string().contains("max_in_progress is 2"),
                "{refused}"
            );

            let one = ready_task(&repo, &db, "files", "One").await;
            let two = ready_task(&repo, &db, "files", "Two").await;
            repo.set_files("files", "orch", &one.id, files(&["src/lib.rs"]))
                .await
                .unwrap();
            repo.set_files("files", "orch", &two.id, files(&["src/lib.rs"]))
                .await
                .unwrap();
            let results = start_together(&repo, "files", &one, &two, None).await;
            assert!(
                results.iter().filter(|result| result.is_ok()).count() == 1,
                "{results:?}"
            );
            let refused =
                results.into_iter().find_map(|result| result.err()).unwrap();
            assert!(refused.to_string().contains("overlap"), "{refused}");
        });
    }

    /// Two agents start `one` and `two` at the same moment under `max`;
    /// their results, in that order.
    async fn start_together(
        repo: &Arc<SurrealTasks>,
        project: &str,
        one: &Task,
        two: &Task,
        max: Option<u32>,
    ) -> Vec<Result<Task, TaskError>> {
        let mut starts = Vec::new();
        for (actor, task) in [("worker-1", one), ("worker-2", two)] {
            let repo = repo.clone();
            let task = task.clone();
            let project = project.to_string();
            starts.push(tokio::spawn(async move {
                repo.transition(
                    &project,
                    actor,
                    &task.id,
                    start_request(&task, max, None),
                )
                .await
            }));
        }
        let mut results = Vec::new();
        for start in starts {
            results.push(start.await.unwrap());
        }
        results
    }

    /// A start makes the actor the owner of a task that had none and says
    /// so with an `owner` event after the move; an owner is never replaced.
    /// A resume or a return from approval is no start: none of the three
    /// checks applies to it, so what was accepted at the start stands.
    #[test]
    fn a_start_claims_an_unowned_task_and_never_replaces_an_owner() {
        scenario(async {
            let (repo, db) = tasks().await;
            let ready = ready_task(&repo, &db, "project", "Unowned").await;
            assert!(ready.assignee.is_none());
            let started = repo
                .transition(
                    "project",
                    "worker-1",
                    &ready.id,
                    start_request(&ready, None, None),
                )
                .await
                .unwrap();
            assert_eq!(started.assignee.as_deref(), Some("worker-1"));
            assert_eq!(started.version, ready.version + 1);
            assert_eq!(
                kinds(&repo, "project", &ready.id).await,
                [
                    EventKind::Created,
                    EventKind::Transition,
                    EventKind::Transition,
                    EventKind::Owner
                ]
            );
            let events = repo.events("project", "orch", &ready.id).await.unwrap();
            let owner = events.last().unwrap();
            assert_eq!(owner.actor, "worker-1");
            assert!(owner.body.is_empty() && owner.data.is_null());
            assert!(
                owner.at > events[events.len() - 2].at,
                "ordered after the move"
            );

            // An owner stays: another actor starts the task and nothing
            // says it was claimed.
            let owned = repo.create("project", "orch", new("Owned")).await.unwrap();
            let owned = repo
                .update_fields(
                    "project",
                    "orch",
                    &owned.id,
                    set_request(
                        owned.version,
                        TaskPatch {
                            assignee: Some("orch".into()),
                            ..empty_patch()
                        },
                    ),
                )
                .await
                .unwrap();
            seed_position(&db, "project", &owned.id, pos("ready"), true).await;
            let started = repo
                .transition(
                    "project",
                    "worker-2",
                    &owned.id,
                    start_request(&owned, None, None),
                )
                .await
                .unwrap();
            assert_eq!(started.assignee.as_deref(), Some("orch"));
            assert_eq!(
                kinds(&repo, "project", &owned.id).await,
                [EventKind::Created, EventKind::Set, EventKind::Transition]
            );

            // A task in progress without an owner, blocked, then resumed by
            // another agent beside a task in progress on the same files and
            // under a limit of one: it is resumed and stays unowned.
            let holder = start_task(&repo, &db, "resumes", "Holder").await;
            repo.set_files("resumes", "orch", &holder.id, files(&["src/lib.rs"]))
                .await
                .unwrap();
            let resumed = repo
                .create("resumes", "orch", new("Resumed"))
                .await
                .unwrap();
            repo.set_files("resumes", "orch", &resumed.id, files(&["src/lib.rs"]))
                .await
                .unwrap();
            seed_position(
                &db,
                "resumes",
                &resumed.id,
                pos("in-progress/fix"),
                true,
            )
            .await;
            let mut blocking = move_to(resumed.version, Status::Blocked, None);
            blocking.reason = Some("waiting".into());
            let blocked = repo
                .transition("resumes", "worker-3", &resumed.id, blocking)
                .await
                .unwrap();
            assert_eq!(kinds(&repo, "resumes", &resumed.id).await.len(), 2);
            let mut resuming =
                move_to(blocked.version, Status::InProgress, Some(Stage::Fix));
            resuming.max_in_progress = Some(1);
            let resumed = repo
                .transition("resumes", "worker-3", &resumed.id, resuming)
                .await
                .unwrap();
            assert_eq!(
                (resumed.status, resumed.stage),
                (Status::InProgress, Some(Stage::Fix))
            );
            assert!(resumed.assignee.is_none(), "a resume claims nothing");
            assert_eq!(
                kinds(&repo, "resumes", &resumed.id).await,
                [
                    EventKind::Created,
                    EventKind::Blocked,
                    EventKind::Transition
                ]
            );

            // Coming back from approval to fix is no start either.
            let returning = repo
                .create("resumes", "orch", new("Returning"))
                .await
                .unwrap();
            repo.set_files(
                "resumes",
                "orch",
                &returning.id,
                files(&["src/lib.rs"]),
            )
            .await
            .unwrap();
            seed_position(&db, "resumes", &returning.id, pos("approval"), true)
                .await;
            let mut fixing =
                move_to(returning.version, Status::InProgress, Some(Stage::Fix));
            fixing.max_in_progress = Some(1);
            let returned = repo
                .transition("resumes", "worker-4", &returning.id, fixing)
                .await
                .unwrap();
            assert_eq!(returned.status, Status::InProgress);
            assert!(returned.assignee.is_none());
            assert_eq!(
                kinds(&repo, "resumes", &returning.id).await,
                [EventKind::Created, EventKind::Transition]
            );
        });
    }

    /// A start on files that tasks in progress also plan to change is
    /// refused, naming each task and the files it shares; with a reason the
    /// start goes ahead and an `overlap` event lands on every task involved.
    /// Tasks that are ready, done, or of another project do not count, and
    /// a task with its own files starts beside the rest.
    #[test]
    fn a_start_on_shared_files_is_refused_unless_a_reason_is_recorded_on_both_sides()
     {
        scenario(async {
            let (repo, db) = tasks().await;
            let holder = start_task(&repo, &db, "project", "Holder").await;
            repo.set_files(
                "project",
                "orch",
                &holder.id,
                files(&["src/lib.rs", "src/main.rs"]),
            )
            .await
            .unwrap();
            // Not in progress, so no answer needed: a ready task, a done
            // task, and an in-progress task of another project.
            let ready = ready_task(&repo, &db, "project", "Waiting").await;
            let done = repo.create("project", "orch", new("Done")).await.unwrap();
            repo.set_files("project", "orch", &done.id, files(&["src/lib.rs"]))
                .await
                .unwrap();
            seed_position(&db, "project", &done.id, pos("done"), true).await;
            start_task(&repo, &db, "other", "Foreign").await;
            repo.set_files("other", "orch", "task-foreign", files(&["src/lib.rs"]))
                .await
                .unwrap();

            // A second task in progress shares another of the files.
            let second = start_task(&repo, &db, "project", "Second").await;
            repo.set_files("project", "orch", &second.id, files(&["src/util.rs"]))
                .await
                .unwrap();
            repo.set_files(
                "project",
                "orch",
                &ready.id,
                files(&["src/lib.rs", "src/util.rs", "docs/new.md"]),
            )
            .await
            .unwrap();

            let error = repo
                .transition(
                    "project",
                    "worker-2",
                    &ready.id,
                    start_request(&ready, None, None),
                )
                .await
                .unwrap_err();
            let message = error.to_string();
            assert!(matches!(error, TaskError::Invalid(_)), "{error}");
            assert!(
                message.contains(&format!("{} (src/lib.rs)", holder.id))
                    && message.contains(&format!("{} (src/util.rs)", second.id)),
                "{message}"
            );
            assert!(
                !message.contains("src/main.rs")
                    && !message.contains("docs/new.md"),
                "only the shared files: {message}"
            );
            assert!(
                message.contains("start again with --overlap \"<reason>\""),
                "{message}"
            );
            // Refused: neither task changed.
            let stored = repo.get("project", &ready.id, None).await.unwrap();
            assert_eq!(stored.task["status"], json!("ready"));
            assert!(stored.task.get("assignee").is_none(), "not claimed");
            assert_eq!(kinds(&repo, "project", &ready.id).await.len(), 2);
            assert_eq!(kinds(&repo, "project", &holder.id).await.len(), 4);

            // A blank reason is no reason, with or without an overlap.
            for reason in ["", " \n"] {
                let error = repo
                    .transition(
                        "project",
                        "worker-2",
                        &ready.id,
                        start_request(&ready, None, Some(reason)),
                    )
                    .await
                    .unwrap_err();
                assert_eq!(error.to_string(), "the overlap reason is empty");
            }
            let long = "é".repeat(MAX_COMMENT + 1);
            let error = repo
                .transition(
                    "project",
                    "worker-2",
                    &ready.id,
                    start_request(&ready, None, Some(&long)),
                )
                .await
                .unwrap_err();
            assert!(matches!(error, TaskError::Invalid(_)), "{error}");

            // With a reason the start goes ahead, and every task involved
            // records why: the started one naming both, each of those naming
            // it with only the files the two share.
            let before = repo.get("project", &holder.id, None).await.unwrap().task;
            let started = repo
                .transition(
                    "project",
                    "worker-2",
                    &ready.id,
                    start_request(&ready, None, Some("the edits do not meet")),
                )
                .await
                .unwrap();
            assert_eq!(
                (started.status, started.assignee.as_deref()),
                (Status::InProgress, Some("worker-2"))
            );
            let mut with = vec![holder.id.clone(), second.id.clone()];
            with.sort();
            let events = repo.events("project", "orch", &ready.id).await.unwrap();
            assert_eq!(
                events.iter().map(|event| event.kind).collect::<Vec<_>>(),
                [
                    EventKind::Created,
                    EventKind::Transition,
                    EventKind::Transition,
                    EventKind::Owner,
                    EventKind::Overlap
                ]
            );
            let overlap = events.last().unwrap();
            assert_eq!(overlap.actor, "worker-2");
            assert_eq!(
                overlap.data,
                json!({
                    "reason": "the edits do not meet",
                    "with": with,
                    "paths": ["src/lib.rs", "src/util.rs"]
                })
            );

            let after = repo.get("project", &holder.id, None).await.unwrap().task;
            assert_eq!(after["version"], before["version"], "not mutated");
            assert_eq!(after["assignee"], before["assignee"], "still orch's");
            assert!(
                after["updated"].as_i64() > before["updated"].as_i64(),
                "its history grew"
            );
            let events = repo.events("project", "orch", &holder.id).await.unwrap();
            let overlap = events.last().unwrap();
            assert_eq!(overlap.kind, EventKind::Overlap);
            assert_eq!(overlap.actor, "worker-2");
            assert_eq!(
                overlap.data,
                json!({
                    "reason": "the edits do not meet",
                    "with": [ready.id],
                    "paths": ["src/lib.rs"]
                })
            );
            let events = repo.events("project", "orch", &second.id).await.unwrap();
            assert_eq!(
                events.last().unwrap().data,
                json!({
                    "reason": "the edits do not meet",
                    "with": [ready.id],
                    "paths": ["src/util.rs"]
                })
            );

            // A task with its own files starts beside all three; a reason
            // given then records nothing.
            let apart = ready_task(&repo, &db, "project", "Apart").await;
            repo.set_files("project", "orch", &apart.id, files(&["docs/apart.md"]))
                .await
                .unwrap();
            let started = repo
                .transition(
                    "project",
                    "worker-3",
                    &apart.id,
                    start_request(&apart, None, Some("just in case")),
                )
                .await
                .unwrap();
            assert_eq!(started.status, Status::InProgress);
            assert_eq!(
                kinds(&repo, "project", &apart.id).await.last(),
                Some(&EventKind::Owner)
            );
        });
    }

    /// A task's files are replaced as a whole set, in one transaction: the
    /// edges not named again are deleted, and a file row is made once for a
    /// project and path and shared by the tasks naming it. Nothing else
    /// about the task moves.
    #[test]
    fn set_files_replaces_the_whole_set_and_shares_file_rows() {
        scenario(async {
            let (repo, db) = tasks().await;
            let first = repo.create("project", "orch", new("First")).await.unwrap();
            let second =
                repo.create("project", "orch", new("Second")).await.unwrap();
            let foreign =
                repo.create("other", "orch", new("Foreign")).await.unwrap();

            let reply = repo
                .set_files(
                    "project",
                    "worker-1",
                    &first.id,
                    files(&["src/b.rs", "src/a.rs"]),
                )
                .await
                .unwrap();
            let sorted = FilesReply {
                task: first.id.clone(),
                files: files(&["src/a.rs", "src/b.rs"]),
            };
            assert_eq!(reply, sorted);
            assert_eq!(repo.files("project", &first.id).await.unwrap(), sorted);
            assert_eq!(repo.files("project", "task-first").await.unwrap(), sorted);
            assert_eq!(graph(&db).await, (2, 2));

            // Replacing keeps a file named again, adds a new one, and drops
            // the edges to the rest; the file rows stay.
            let reply = repo
                .set_files(
                    "project",
                    "worker-1",
                    "task-first",
                    files(&["src/c.rs", "src/a.rs"]),
                )
                .await
                .unwrap();
            assert_eq!(reply.files, ["src/a.rs", "src/c.rs"]);
            assert_eq!(graph(&db).await, (3, 2));

            // Another task of the project shares those rows; another
            // project gets rows of its own.
            repo.set_files(
                "project",
                "worker-2",
                &second.id,
                files(&["src/a.rs", "src/b.rs"]),
            )
            .await
            .unwrap();
            assert_eq!(graph(&db).await, (3, 4));
            repo.set_files("other", "orch", &foreign.id, files(&["src/a.rs"]))
                .await
                .unwrap();
            assert_eq!(graph(&db).await, (4, 5));
            assert_eq!(
                rows(
                    &db,
                    "SELECT project, path FROM file WHERE path = 'src/a.rs' ORDER BY project"
                )
                .await,
                [
                    json!({"project": "other", "path": "src/a.rs"}),
                    json!({"project": "project", "path": "src/a.rs"})
                ]
            );

            // An empty set clears the task's files and nothing else's.
            let reply = repo
                .set_files("project", "orch", &first.id, Vec::new())
                .await
                .unwrap();
            assert_eq!(reply.files, Vec::<String>::new());
            assert_eq!(graph(&db).await, (4, 3));
            assert_eq!(
                repo.files("project", &second.id).await.unwrap().files,
                ["src/a.rs", "src/b.rs"]
            );

            // Nothing about the task moved, and no event was written.
            let stored = repo.get("project", &first.id, None).await.unwrap().task;
            assert_eq!(
                (stored["version"].clone(), stored["updated"].clone()),
                (json!(first.version), json!(first.updated))
            );
            assert_eq!(
                kinds(&repo, "project", &first.id).await,
                [EventKind::Created]
            );

            // A path at the length limit is stored; what the API refuses is
            // refused here too, before anything is written.
            let mut longest = format!("a/{}", "b".repeat(MAX_FILE_PATH - 2));
            assert_eq!(longest.chars().count(), MAX_FILE_PATH);
            repo.set_files("project", "orch", &first.id, vec![longest.clone()])
                .await
                .unwrap();
            longest.push('c');
            let invalid = [
                (files(&["src/a.rs", "src/a.rs"]), "occurs more than once"),
                (files(&["/abs.rs"]), "invalid file path \"/abs.rs\""),
                (files(&["../x.rs"]), "invalid file path"),
                (files(&["src/../x.rs"]), "invalid file path"),
                (files(&["./x.rs"]), "invalid file path"),
                (files(&["src//x.rs"]), "invalid file path"),
                (files(&["src/"]), "invalid file path"),
                (vec![String::new()], "invalid file path"),
                (vec![longest], "invalid file path"),
                (files(&["ok.rs", "bad/../rs"]), "invalid file path"),
            ];
            for (files, expected) in invalid {
                let error = repo
                    .set_files("project", "orch", &first.id, files)
                    .await
                    .unwrap_err();
                assert!(matches!(error, TaskError::Invalid(_)), "{error}");
                assert!(error.to_string().contains(expected), "{error}");
            }
            let too_many: Vec<String> =
                (0..=MAX_FILES).map(|n| format!("src/{n}.rs")).collect();
            let error = repo
                .set_files("project", "orch", &first.id, too_many)
                .await
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "the task names {} files; the maximum is {MAX_FILES}",
                    MAX_FILES + 1
                )
            );
            assert!(matches!(
                repo.set_files("project", "Bad Actor", &first.id, files(&["x.rs"]))
                    .await,
                Err(TaskError::Invalid(_))
            ));
            assert_eq!(graph(&db).await, (5, 4));

            // An unknown task, and a task of another project, are not found.
            for (project, id) in [
                ("project", "zzzz".to_string()),
                ("project", "task-foreign".to_string()),
                ("other", first.id.clone()),
            ] {
                assert!(matches!(
                    repo.set_files(project, "orch", &id, files(&["x.rs"])).await,
                    Err(TaskError::NotFound(_))
                ));
                assert!(matches!(
                    repo.files(project, &id).await,
                    Err(TaskError::NotFound(_))
                ));
            }
            assert_eq!(graph(&db).await, (5, 4));
        });
    }

    /// Conflicts are every pair of the project's tasks that are neither done
    /// nor dropped and share a file, each with the shared files, listed once
    /// with the lower short id first and ordered by it. `task` keeps the
    /// pairs it is in.
    #[test]
    fn conflicts_pair_every_two_tasks_that_share_a_file_unless_closed() {
        scenario(async {
            let (repo, db) = tasks().await;
            let active = start_task(&repo, &db, "project", "Active").await;
            repo.set_files(
                "project",
                "orch",
                &active.id,
                files(&["src/lib.rs", "src/main.rs"]),
            )
            .await
            .unwrap();
            let ready = ready_task(&repo, &db, "project", "Ready").await;
            repo.set_files(
                "project",
                "orch",
                &ready.id,
                files(&["src/main.rs", "src/lib.rs", "docs/new.md"]),
            )
            .await
            .unwrap();
            let third = ready_task(&repo, &db, "project", "Third").await;
            repo.set_files("project", "orch", &third.id, files(&["src/lib.rs"]))
                .await
                .unwrap();
            let blocked = repo
                .create("project", "orch", new("Blocked"))
                .await
                .unwrap();
            repo.set_files(
                "project",
                "orch",
                &blocked.id,
                files(&["src/main.rs", "docs/new.md"]),
            )
            .await
            .unwrap();
            seed_position(&db, "project", &blocked.id, pos("blocked"), true).await;
            // Done and dropped tasks are out, whatever they name.
            let done = repo.create("project", "orch", new("Done")).await.unwrap();
            let dropped = repo
                .create("project", "orch", new("Dropped"))
                .await
                .unwrap();
            for closed in [&done, &dropped] {
                repo.set_files(
                    "project",
                    "orch",
                    &closed.id,
                    files(&["src/lib.rs"]),
                )
                .await
                .unwrap();
                let status = if closed.id == done.id {
                    Status::Done
                } else {
                    Status::Dropped
                };
                seed_position(
                    &db,
                    "project",
                    &closed.id,
                    Position {
                        status,
                        stage: None,
                    },
                    true,
                )
                .await;
            }
            let apart = ready_task(&repo, &db, "project", "Apart").await;
            repo.set_files("project", "orch", &apart.id, files(&["docs/apart.md"]))
                .await
                .unwrap();
            let foreign = start_task(&repo, &db, "other", "Foreign").await;
            repo.set_files("other", "orch", &foreign.id, files(&["src/lib.rs"]))
                .await
                .unwrap();

            let mut expected = vec![
                pair(&active, &ready, &["src/lib.rs", "src/main.rs"]),
                pair(&active, &third, &["src/lib.rs"]),
                pair(&ready, &third, &["src/lib.rs"]),
                pair(&active, &blocked, &["src/main.rs"]),
                pair(&ready, &blocked, &["docs/new.md", "src/main.rs"]),
            ];
            expected.sort_by(|x, y| (&x.a, &x.b).cmp(&(&y.a, &y.b)));
            assert_eq!(expected.len(), 5);
            assert_eq!(repo.conflicts("project", None).await.unwrap(), expected);
            let none = Vec::<Conflict>::new();
            assert!(repo.conflicts("other", None).await.unwrap().is_empty());

            // One task's pairs, by id or by slug.
            let including = |task: &Task| -> Vec<Conflict> {
                expected
                    .iter()
                    .filter(|pair| pair.a == task.id || pair.b == task.id)
                    .cloned()
                    .collect()
            };
            assert_eq!(
                repo.conflicts("project", Some(&active.id)).await.unwrap(),
                including(&active)
            );
            assert_eq!(
                repo.conflicts("project", Some("task-ready")).await.unwrap(),
                including(&ready)
            );
            assert_eq!(including(&active).len(), 3);
            for closed in [&done, &dropped, &apart] {
                assert_eq!(
                    repo.conflicts("project", Some(&closed.id)).await.unwrap(),
                    none
                );
            }
            for task in ["zzzz", "task-foreign"] {
                assert!(matches!(
                    repo.conflicts("project", Some(task)).await,
                    Err(TaskError::NotFound(_))
                ));
            }
            assert!(matches!(
                repo.conflicts("other", Some(&active.id)).await,
                Err(TaskError::NotFound(_))
            ));
        });
    }

    /// Deleting a task takes its file edges with it; the file rows stay for
    /// the tasks that still name them.
    #[test]
    fn deleting_a_task_removes_its_file_edges() {
        scenario(async {
            let (repo, db) = tasks().await;
            let closed =
                repo.create("project", "orch", new("Closed")).await.unwrap();
            let kept = repo.create("project", "orch", new("Kept")).await.unwrap();
            repo.set_files(
                "project",
                "orch",
                &closed.id,
                files(&["src/a.rs", "src/b.rs"]),
            )
            .await
            .unwrap();
            repo.set_files("project", "orch", &kept.id, files(&["src/a.rs"]))
                .await
                .unwrap();
            assert_eq!(graph(&db).await, (2, 3));
            db.query("UPDATE task SET status = 'done' WHERE short = $short")
                .bind(json!({ "short": closed.id }))
                .await
                .unwrap()
                .check()
                .unwrap();
            assert_eq!(
                repo.delete("project", "orch", &closed.id, closed.version)
                    .await
                    .unwrap(),
                closed.id
            );
            assert_eq!(graph(&db).await, (2, 1));
            assert!(matches!(
                repo.files("project", &closed.id).await,
                Err(TaskError::NotFound(_))
            ));
            assert_eq!(
                repo.files("project", &kept.id).await.unwrap().files,
                ["src/a.rs"]
            );
            assert!(repo.conflicts("project", None).await.unwrap().is_empty());
        });
    }

    #[test]
    fn draft_ready_requires_approval_and_snapshots_the_current_scope() {
        scenario(async {
            let (repo, db) = tasks().await;
            let mut new = new("Approval");
            new.scope = vec!["old".into()];
            let created = repo.create("project", "orch", new).await.unwrap();
            let error = repo
                .transition(
                    "project",
                    "orch",
                    &created.id,
                    move_to(created.version, Status::Ready, None),
                )
                .await
                .unwrap_err();
            assert!(error.to_string().contains("approval"), "{error}");
            seed_position(&db, "project", &created.id, pos("draft"), true).await;
            db.query("UPDATE task SET scope = $scope WHERE short = $short")
                .bind(json!({"scope": ["current"], "short": created.id}))
                .await
                .unwrap()
                .check()
                .unwrap();
            let ready = repo
                .transition(
                    "project",
                    "orch",
                    &created.id,
                    move_to(created.version, Status::Ready, None),
                )
                .await
                .unwrap();
            assert_eq!(ready.approved_scope, ["current"]);
        });
    }

    #[test]
    fn draft_approval_marks_the_draft_and_records_every_approval() {
        scenario(async {
            let (repo, db) = tasks().await;
            let created = repo
                .create("project", "orch", new("Approvals"))
                .await
                .unwrap();
            assert!(!created.approved);

            let approved = repo
                .approve(
                    "project",
                    "orch",
                    &created.id,
                    ApproveRequest {
                        version: created.version,
                    },
                )
                .await
                .unwrap();
            assert_eq!(approved.version, 2);
            assert!(approved.approved);
            assert!(matches!(
                repo.approve(
                    "project",
                    "orch",
                    &created.id,
                    ApproveRequest {
                        version: created.version,
                    },
                )
                .await,
                Err(TaskError::Conflict { current: 2 })
            ));
            let replaced = repo
                .approve(
                    "project",
                    "orch",
                    &created.id,
                    ApproveRequest {
                        version: approved.version,
                    },
                )
                .await
                .unwrap();
            assert_eq!(replaced.version, 3);
            assert!(replaced.approved);
            let events = repo.events("project", "orch", &created.id).await.unwrap();
            assert_eq!(
                events.iter().map(|event| event.kind).collect::<Vec<_>>(),
                [
                    EventKind::Created,
                    EventKind::DraftApproved,
                    EventKind::DraftApproved
                ]
            );
            assert!(events[1].body.is_empty());

            for at in pipeline::all_positions()
                .into_iter()
                .filter(|at| at.status != Status::Draft)
            {
                seed_position(&db, "project", &created.id, at, true).await;
                let error = repo
                    .approve(
                        "project",
                        "orch",
                        &created.id,
                        ApproveRequest {
                            version: replaced.version,
                        },
                    )
                    .await
                    .unwrap_err();
                assert!(matches!(error, TaskError::Invalid(_)));
                assert!(
                    error.to_string().contains(&at.status.to_string()),
                    "{error}"
                );
            }
            assert_eq!(
                repo.events("project", "orch", &created.id)
                    .await
                    .unwrap()
                    .len(),
                3
            );
        });
    }

    #[test]
    fn scope_changes_skip_existing_adds_and_leave_the_approved_scope_alone() {
        scenario(async {
            let (repo, db) = tasks().await;
            let mut new = new("Scope changes");
            new.scope = vec!["src".into(), "old".into()];
            let created = repo.create("project", "orch", new).await.unwrap();
            db.query(
                "UPDATE task SET approved_scope = $approved WHERE short = $short",
            )
            .bind(json!({"approved": ["approved"], "short": created.id}))
            .await
            .unwrap()
            .check()
            .unwrap();
            let request = ScopeRequest {
                version: created.version,
                add: vec!["src".into(), "new".into(), "new".into()],
                remove: vec!["old".into()],
                reason: "the implementation moved".into(),
            };
            let changed = repo
                .change_scope("project", "orch", &created.id, request.clone())
                .await
                .unwrap();
            assert_eq!(changed.version, 2);
            assert_eq!(changed.scope, ["src", "new"]);
            assert_eq!(changed.approved_scope, ["approved"]);
            let events = repo.events("project", "orch", &created.id).await.unwrap();
            assert_eq!(events.last().unwrap().kind, EventKind::Scope);
            assert_eq!(events.last().unwrap().body, request.reason);
            assert_eq!(
                events.last().unwrap().data,
                json!({"add": request.add, "remove": request.remove})
            );

            let skipped = repo
                .change_scope(
                    "project",
                    "orch",
                    &created.id,
                    ScopeRequest {
                        version: changed.version,
                        add: vec!["src".into()],
                        remove: Vec::new(),
                        reason: "already included".into(),
                    },
                )
                .await
                .unwrap();
            assert_eq!(skipped.version, 3);
            assert_eq!(skipped.scope, ["src", "new"]);
            assert_eq!(skipped.approved_scope, ["approved"]);
            assert!(matches!(
                repo.change_scope(
                    "project",
                    "orch",
                    &created.id,
                    ScopeRequest {
                        version: changed.version,
                        add: vec!["stale".into()],
                        remove: Vec::new(),
                        reason: "stale".into(),
                    },
                )
                .await,
                Err(TaskError::Conflict { current: 3 })
            ));
            assert_eq!(
                repo.events("project", "orch", &created.id)
                    .await
                    .unwrap()
                    .len(),
                3
            );
        });
    }

    #[test]
    fn scope_validates_paths_reasons_and_membership_before_writing() {
        scenario(async {
            let (repo, _) = tasks().await;
            let mut new = new("Scope refusals");
            new.scope = vec!["src".into()];
            let created = repo.create("project", "orch", new).await.unwrap();
            let request = |add: Vec<String>, remove: Vec<String>, reason: &str| {
                ScopeRequest {
                    version: created.version,
                    add,
                    remove,
                    reason: reason.into(),
                }
            };
            for invalid in [
                request(Vec::new(), Vec::new(), "no paths"),
                request(vec!["new".into()], Vec::new(), ""),
                request(vec!["new".into()], Vec::new(), " \n"),
                request(
                    vec!["new".into()],
                    Vec::new(),
                    &"é".repeat(MAX_COMMENT + 1),
                ),
                request(vec!["new".into()], vec!["missing".into()], "missing"),
            ] {
                assert!(matches!(
                    repo.change_scope("project", "orch", &created.id, invalid)
                        .await,
                    Err(TaskError::Invalid(_))
                ));
            }
            for path in [
                String::new(),
                "   ".into(),
                "/absolute".into(),
                "../outside".into(),
                "src/../outside".into(),
                "é".repeat(513),
            ] {
                for remove in [false, true] {
                    let invalid = if remove {
                        request(Vec::new(), vec![path.clone()], "bad path")
                    } else {
                        request(vec![path.clone()], Vec::new(), "bad path")
                    };
                    assert!(matches!(
                        repo.change_scope("project", "orch", &created.id, invalid)
                            .await,
                        Err(TaskError::Invalid(_))
                    ));
                }
            }
            let stored = repo.get("project", &created.id, None).await.unwrap();
            assert_eq!(stored.task["version"], 1);
            assert_eq!(stored.task["scope"], json!(["src"]));
            assert_eq!(
                repo.events("project", "orch", &created.id)
                    .await
                    .unwrap()
                    .len(),
                1
            );

            let boundary = "é".repeat(512);
            let changed = repo
                .change_scope(
                    "project",
                    "orch",
                    &created.id,
                    request(vec![boundary.clone()], Vec::new(), "at the limit"),
                )
                .await
                .unwrap();
            assert_eq!(changed.scope, ["src", &boundary]);
        });
    }

    #[test]
    fn scope_is_allowed_only_while_the_task_is_open() {
        scenario(async {
            let (repo, db) = tasks().await;
            let created = repo
                .create("project", "orch", new("Scope status"))
                .await
                .unwrap();
            db.query(
                "UPDATE task SET approved_scope = $approved WHERE short = $short",
            )
            .bind(json!({"approved": ["approved"], "short": created.id}))
            .await
            .unwrap()
            .check()
            .unwrap();
            let mut current = created;
            for (index, at) in pipeline::all_positions().into_iter().enumerate() {
                seed_position(&db, "project", &current.id, at, true).await;
                let result = repo
                    .change_scope(
                        "project",
                        "orch",
                        &current.id,
                        ScopeRequest {
                            version: current.version,
                            add: vec![format!("path-{index}")],
                            remove: Vec::new(),
                            reason: "an open status accepts scope changes".into(),
                        },
                    )
                    .await;
                if is_open(at.status) {
                    current = result.unwrap();
                    assert_eq!(current.approved_scope, ["approved"]);
                } else {
                    let error = result.unwrap_err();
                    assert!(matches!(error, TaskError::Invalid(_)));
                    assert!(
                        error.to_string().contains(&at.status.to_string()),
                        "{error}"
                    );
                }
            }
            assert_eq!(current.version, 8);
            assert_eq!(
                repo.events("project", "orch", &current.id)
                    .await
                    .unwrap()
                    .len(),
                8
            );
        });
    }

    #[test]
    fn done_comes_only_from_approval_and_records_an_accepted_event() {
        scenario(async {
            let (repo, db) = tasks().await;
            let created = repo
                .create("project", "orch", new("Acceptance"))
                .await
                .unwrap();
            for from in pipeline::all_positions()
                .into_iter()
                .filter(|at| at.status != Status::Approval)
            {
                seed_position(&db, "project", &created.id, from, true).await;
                let error = repo
                    .transition(
                        "project",
                        "orch",
                        &created.id,
                        move_to(created.version, Status::Done, None),
                    )
                    .await
                    .unwrap_err();
                assert!(matches!(error, TaskError::Invalid(_)));
                assert!(error.to_string().contains("illegal task move"), "{error}");
            }
            let stored = repo.get("project", &created.id, None).await.unwrap();
            assert_eq!(stored.task["version"], 1);
            assert_eq!(
                repo.events("project", "orch", &created.id)
                    .await
                    .unwrap()
                    .len(),
                1
            );

            seed_position(&db, "project", &created.id, pos("approval"), true).await;
            let done = repo
                .transition(
                    "project",
                    "orch",
                    &created.id,
                    move_to(created.version, Status::Done, None),
                )
                .await
                .unwrap();
            assert_eq!(done.status, Status::Done);
            assert_eq!(done.version, 2);
            let events = repo.events("project", "orch", &created.id).await.unwrap();
            let accepted = events.last().unwrap();
            assert_eq!(accepted.kind, EventKind::Accepted);
            assert!(accepted.body.is_empty());
            assert_eq!(accepted.data, json!({"from": "approval"}));
        });
    }

    #[test]
    fn verify_fix_counts_attempts_and_blocks_past_the_cap() {
        scenario(async {
            let (repo, db) = tasks().await;
            let mut active = start_task(&repo, &db, "project", "Repairs").await;
            active = repo
                .transition(
                    "project",
                    "orch",
                    &active.id,
                    move_to(
                        active.version,
                        Status::InProgress,
                        Some(Stage::Verify),
                    ),
                )
                .await
                .unwrap();
            let mut request =
                move_to(active.version, Status::InProgress, Some(Stage::Fix));
            request.max_attempts = Some(1);
            let fixed = repo
                .transition("project", "orch", &active.id, request)
                .await
                .unwrap();
            assert_eq!(fixed.status, Status::InProgress);
            assert_eq!(fixed.stage, Some(Stage::Fix));
            assert_eq!(fixed.attempts, 1);
            let verify = repo
                .transition(
                    "project",
                    "orch",
                    &fixed.id,
                    move_to(fixed.version, Status::InProgress, Some(Stage::Verify)),
                )
                .await
                .unwrap();
            let mut request =
                move_to(verify.version, Status::InProgress, Some(Stage::Fix));
            request.max_attempts = Some(1);
            let blocked = repo
                .transition("project", "orch", &verify.id, request)
                .await
                .unwrap();
            assert_eq!(blocked.status, Status::Blocked);
            assert_eq!(blocked.stage, None);
            assert_eq!(blocked.attempts, 2);
            assert_eq!(
                blocked.blocked_reason.as_deref(),
                Some("repair budget exhausted after 2 attempts")
            );
            let events = repo.events("project", "orch", &active.id).await.unwrap();
            assert_eq!(events.last().unwrap().kind, EventKind::Blocked);
            assert_eq!(
                events.last().unwrap().body,
                "repair budget exhausted after 2 attempts"
            );

            let ready = repo
                .transition(
                    "project",
                    "orch",
                    &blocked.id,
                    move_to(blocked.version, Status::Ready, None),
                )
                .await
                .unwrap();
            assert!(ready.blocked_reason.is_none());
        });
    }

    #[test]
    fn block_and_drop_require_reasons_and_record_them_as_event_bodies() {
        scenario(async {
            let (repo, _) = tasks().await;
            let created = repo
                .create("project", "orch", new("Reasons"))
                .await
                .unwrap();
            for status in [Status::Blocked, Status::Dropped] {
                for reason in [None, Some(""), Some("  \n")] {
                    let mut request = move_to(created.version, status, None);
                    request.reason = reason.map(str::to_string);
                    assert!(matches!(
                        repo.transition("project", "orch", &created.id, request)
                            .await,
                        Err(TaskError::Invalid(_))
                    ));
                }
            }
            assert_eq!(
                repo.events("project", "orch", &created.id)
                    .await
                    .unwrap()
                    .len(),
                1
            );
            let mut request = move_to(created.version, Status::Blocked, None);
            request.reason = Some("waiting for review".into());
            let blocked = repo
                .transition("project", "orch", &created.id, request)
                .await
                .unwrap();
            assert_eq!(
                blocked.blocked_reason.as_deref(),
                Some("waiting for review")
            );
            let events = repo.events("project", "orch", &created.id).await.unwrap();
            assert_eq!(events.last().unwrap().kind, EventKind::Blocked);
            assert_eq!(events.last().unwrap().body, "waiting for review");

            let mut request = move_to(blocked.version, Status::Dropped, None);
            request.reason = Some("no longer needed".into());
            let dropped = repo
                .transition("project", "orch", &blocked.id, request)
                .await
                .unwrap();
            assert_eq!(dropped.status, Status::Dropped);
            assert!(dropped.blocked_reason.is_none());
            let events = repo.events("project", "orch", &blocked.id).await.unwrap();
            assert_eq!(events.last().unwrap().kind, EventKind::Dropped);
            assert_eq!(events.last().unwrap().body, "no longer needed");
        });
    }

    #[test]
    fn a_stale_move_version_still_conflicts_without_an_event() {
        scenario(async {
            let (repo, db) = tasks().await;
            let created =
                repo.create("project", "orch", new("Stale")).await.unwrap();
            seed_position(&db, "project", &created.id, pos("draft"), true).await;
            repo.update_fields(
                "project",
                "orch",
                &created.id,
                set_request(
                    created.version,
                    TaskPatch {
                        title: Some("Changed".into()),
                        ..empty_patch()
                    },
                ),
            )
            .await
            .unwrap();
            assert!(matches!(
                repo.transition(
                    "project",
                    "orch",
                    &created.id,
                    move_to(created.version, Status::Ready, None),
                )
                .await,
                Err(TaskError::Conflict { current: 2 })
            ));
            assert_eq!(
                repo.events("project", "orch", &created.id)
                    .await
                    .unwrap()
                    .len(),
                2
            );
        });
    }

    #[test]
    fn comments_advance_updated_not_version_and_events_are_oldest_first() {
        scenario(async {
            let (repo, db) = tasks().await;
            let created = repo
                .create("project", "orch", new("Discuss"))
                .await
                .unwrap();
            let report = repo
                .comment(
                    "project",
                    "worker-1",
                    &created.id,
                    CommentRequest {
                        kind: EventKind::Report,
                        body: "prête".into(),
                    },
                )
                .await
                .unwrap();
            assert_eq!(report.task, created.id);
            assert_eq!(report.kind, EventKind::Report);
            assert_eq!(report.body, "prête");
            assert!(!report.id.is_empty());
            assert!(report.at > created.updated);
            let after =
                repo.list("project", empty_query()).await.unwrap().remove(0);
            assert_eq!(after.version, created.version);
            assert_eq!(after.updated, report.at);
            assert_eq!(
                ids(&repo
                    .list(
                        "project",
                        ListQuery {
                            updated_since: Some(created.updated),
                            ..empty_query()
                        },
                    )
                    .await
                    .unwrap()),
                [created.id.as_str()]
            );

            let remark = repo
                .comment(
                    "project",
                    "orch",
                    &created.id,
                    CommentRequest {
                        kind: EventKind::Remark,
                        body: "noted".into(),
                    },
                )
                .await
                .unwrap();
            let events = repo.events("project", "orch", &created.id).await.unwrap();
            assert_eq!(
                events.iter().map(|event| event.kind).collect::<Vec<_>>(),
                [EventKind::Created, EventKind::Report, EventKind::Remark]
            );
            assert_eq!(events[1], report);
            assert_eq!(events[2], remark);
            for request in [
                CommentRequest {
                    kind: EventKind::Created,
                    body: "x".into(),
                },
                CommentRequest {
                    kind: EventKind::Comment,
                    body: String::new(),
                },
                CommentRequest {
                    kind: EventKind::Comment,
                    body: "é".repeat(MAX_COMMENT + 1),
                },
            ] {
                assert!(matches!(
                    repo.comment("project", "orch", &created.id, request).await,
                    Err(TaskError::Invalid(_))
                ));
            }
            assert!(matches!(
                repo.events("other", "orch", &created.id).await,
                Err(TaskError::NotFound(_))
            ));
            assert_eq!(count(&db, "task_event").await, 3);
        });
    }

    #[test]
    fn links_are_versioned_visible_and_removable_with_clean_refusals() {
        scenario(async {
            let (repo, db) = tasks().await;
            let from = repo.create("project", "orch", new("From")).await.unwrap();
            let to = repo.create("project", "orch", new("To")).await.unwrap();
            let foreign =
                repo.create("other", "orch", new("Foreign")).await.unwrap();
            let request = LinkRequest {
                version: from.version,
                to: to.id.clone(),
                kind: LinkKind::Depends,
                remove: false,
            };
            let linked = repo
                .link("project", "orch", &from.id, request)
                .await
                .unwrap();
            assert_eq!(linked.version, 2);
            assert_eq!(
                repo.get("project", &from.id, None).await.unwrap().links,
                [Link {
                    from: from.id.clone(),
                    to: to.id.clone(),
                    kind: LinkKind::Depends,
                }]
            );
            assert!(matches!(
                repo.link(
                    "project",
                    "orch",
                    &from.id,
                    LinkRequest {
                        version: linked.version,
                        to: to.id.clone(),
                        kind: LinkKind::Depends,
                        remove: false,
                    },
                )
                .await,
                Err(TaskError::Invalid(_))
            ));
            assert!(matches!(
                repo.link(
                    "project",
                    "orch",
                    &from.id,
                    LinkRequest {
                        version: from.version,
                        to: to.id.clone(),
                        kind: LinkKind::Depends,
                        remove: false,
                    },
                )
                .await,
                Err(TaskError::Conflict { current: 2 })
            ));
            for invalid in [
                LinkRequest {
                    version: linked.version,
                    to: from.id.clone(),
                    kind: LinkKind::Blocks,
                    remove: false,
                },
                LinkRequest {
                    version: linked.version,
                    to: "zzzz".into(),
                    kind: LinkKind::Blocks,
                    remove: false,
                },
            ] {
                let error = repo
                    .link("project", "orch", &from.id, invalid)
                    .await
                    .unwrap_err();
                assert!(matches!(
                    error,
                    TaskError::Invalid(_) | TaskError::NotFound(_)
                ));
            }
            assert!(matches!(
                repo.link(
                    "project",
                    "orch",
                    &from.id,
                    LinkRequest {
                        version: linked.version,
                        to: foreign.id.clone(),
                        kind: LinkKind::Blocks,
                        remove: false,
                    },
                )
                .await,
                Err(TaskError::NotFound(_))
            ));
            assert!(matches!(
                repo.link(
                    "other",
                    "orch",
                    &from.id,
                    LinkRequest {
                        version: linked.version,
                        to: to.id.clone(),
                        kind: LinkKind::Blocks,
                        remove: false,
                    },
                )
                .await,
                Err(TaskError::NotFound(_))
            ));

            let unlinked = repo
                .link(
                    "project",
                    "orch",
                    &from.id,
                    LinkRequest {
                        version: linked.version,
                        to: to.id.clone(),
                        kind: LinkKind::Depends,
                        remove: true,
                    },
                )
                .await
                .unwrap();
            assert_eq!(unlinked.version, 3);
            assert!(
                repo.get("project", &from.id, None)
                    .await
                    .unwrap()
                    .links
                    .is_empty()
            );
            let events = repo.events("project", "orch", &from.id).await.unwrap();
            assert_eq!(events.len(), 3);
            assert_eq!(
                events[1].data,
                json!({"link": "depends", "to": to.id, "removed": false})
            );
            assert_eq!(
                events[2].data,
                json!({"link": "depends", "to": to.id, "removed": true})
            );
            assert_eq!(count(&db, "task_link").await, 0);
        });
    }

    #[test]
    fn writes_and_events_in_another_project_are_not_found() {
        scenario(async {
            let (repo, db) = tasks().await;
            let task = repo
                .create("project", "orch", new("Private"))
                .await
                .unwrap();
            let target =
                repo.create("project", "orch", new("Target")).await.unwrap();
            assert!(matches!(
                repo.update_fields(
                    "other",
                    "orch",
                    &task.id,
                    set_request(
                        task.version,
                        TaskPatch {
                            title: Some("Stolen".into()),
                            ..empty_patch()
                        },
                    ),
                )
                .await,
                Err(TaskError::NotFound(_))
            ));
            assert!(matches!(
                repo.transition(
                    "other",
                    "orch",
                    &task.id,
                    move_to(task.version, Status::Done, None),
                )
                .await,
                Err(TaskError::NotFound(_))
            ));
            assert!(matches!(
                repo.comment(
                    "other",
                    "orch",
                    &task.id,
                    CommentRequest {
                        kind: EventKind::Comment,
                        body: "private".into(),
                    },
                )
                .await,
                Err(TaskError::NotFound(_))
            ));
            assert!(matches!(
                repo.events("other", "orch", &task.id).await,
                Err(TaskError::NotFound(_))
            ));
            assert!(matches!(
                repo.link(
                    "other",
                    "orch",
                    &task.id,
                    LinkRequest {
                        version: task.version,
                        to: target.id,
                        kind: LinkKind::Relates,
                        remove: false,
                    },
                )
                .await,
                Err(TaskError::NotFound(_))
            ));
            let stored = repo.list("project", empty_query()).await.unwrap();
            assert_eq!(stored.len(), 2);
            assert!(stored.iter().all(|stored| stored.version == 1));
            assert_eq!(count(&db, "task_event").await, 2);
        });
    }

    #[test]
    fn patch_statements_use_fixed_fragments_and_bound_values() {
        let patch = TaskPatch {
            title: Some("private title".into()),
            labels: Some(vec!["api".into()]),
            assignee: Some("worker-1".into()),
            ..empty_patch()
        };
        let (sql, vars, fields) = patch_assignment(&patch);
        assert_eq!(
            sql,
            "title = $title, labels = $labels, assignee = $assignee"
        );
        assert_eq!(fields, ["title", "labels", "assignee"]);
        assert_eq!(vars["title"], "private title");
        assert!(!sql.contains("private title"));
    }

    #[test]
    fn statements_set_optionals_only_when_given() {
        let mut task = new("Task");
        assert!(!task_statement(&task).contains("parent ="));
        assert!(!task_statement(&task).contains("source ="));
        task.parent = Some("a234".into());
        task.source = Some("spec".into());
        let sql = task_statement(&task);
        for name in ["parent", "source"] {
            assert!(sql.contains(&format!(", {name} = ${name}")), "{sql}");
        }
        assert!(sql.contains("body = $body"), "{sql}");
        for old in ["goal", "plan", "acceptance", "review", "summary"] {
            assert!(!sql.contains(old), "{sql}");
        }
        assert_eq!(set("source", None), "");
        assert_eq!(set("source", Some("spec")), ", source = $source");
    }

    #[test]
    fn only_the_task_short_id_index_counts_as_a_collision() {
        let taken = WriteError::Store(surrealdb::Error::validation(
            "Database index `task_by_project_short` already contains a conflicting value in another record".into(),
            None,
        ));
        assert!(is_taken(&taken));
        for other in [
            WriteError::Store(surrealdb::Error::validation(
                "Database index `task_by_project_slug` already contains a conflicting value".into(),
                None,
            )),
            WriteError::Store(surrealdb::Error::validation(
                "Database index `task_by_project_updated` already contains a conflicting value".into(),
                None,
            )),
            WriteError::Store(surrealdb::Error::validation(
                "Database record `task:one` already exists".into(),
                None,
            )),
            WriteError::Refused(TaskError::Unconfigured),
        ] {
            assert!(!is_taken(&other));
        }
    }
}

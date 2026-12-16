//! Portable store export and import. Export reads every project row in a
//! deterministic order. Import validates references and clashes, then writes
//! one project in one explicit SurrealDB transaction. A project record that
//! exists already is kept as it is unless `replace` is set: only its rows
//! are imported, beside the rows already there. Record keys and all
//! caller values are bound; only fixed SQL fragments and generated variable
//! names are formatted.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use specdev_api::export::{
    CursorExport, Export, FORMAT, ImportCounts, ImportRequest, ImportResponse,
    ProjectExport, ProjectImport, TaskEventExport, TaskLinkExport,
};
use specdev_api::project::{Project, valid_slug};
use specdev_api::routes::valid_mail_id;
use specdev_api::task::{valid_task_id, valid_task_slug};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;

use crate::database::{ClientError, Database, WriteError};

type Refusal = WriteError<TransferError>;

impl From<surrealdb::Error> for Refusal {
    fn from(error: surrealdb::Error) -> Self {
        WriteError::Store(error)
    }
}

/// Why a transfer failed. A clash is a conflict; malformed rows or values are
/// invalid requests; connection and unclassified store failures are upstream.
#[derive(Debug, thiserror::Error)]
pub(crate) enum TransferError {
    #[error("unsupported export format {0}; expected {FORMAT}")]
    Format(u32),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
    #[error(
        "the task store is unconfigured: set SURREALDB_HOST, SURREALDB_NAMESPACE, SURREALDB_NAME, SURREALDB_USER, and SURREALDB_PASSWORD in .env"
    )]
    Unconfigured,
    #[error("the task store failed: {0}")]
    Store(String),
}

/// Read one project, or every project when `project` is `None`.
pub(crate) async fn export_store(
    database: &Database,
    project: Option<&str>,
) -> Result<Export, TransferError> {
    let result = database
        .read(|db| async move {
            let sql = if project.is_some() {
                "SELECT slug, name, description, status, remote, created, updated \
                 FROM project WHERE slug = $slug ORDER BY slug ASC"
            } else {
                "SELECT slug, name, description, status, remote, created, updated \
                 FROM project ORDER BY slug ASC"
            };
            let mut query = db.query(sql);
            if let Some(slug) = project {
                query = query.bind(json!({ "slug": slug }));
            }
            let mut response = query.await?.check()?;
            let mut projects = take::<Project>(&mut response, 0)?;
            projects.sort_by(|a, b| a.slug.cmp(&b.slug));
            let mut exported = Vec::with_capacity(projects.len());
            for project in projects {
                exported.push(export_project(&db, &project).await?);
            }
            let exported_at = watermark(&exported);
            Ok(Export {
                format: FORMAT,
                exported_at,
                projects: exported,
            })
        })
        .await;
    finish(result)
}

/// Restore each project independently. A later project's refusal does not
/// roll back an earlier project's committed transaction.
pub(crate) async fn import_store(
    database: &Database,
    request: &ImportRequest,
) -> Result<ImportResponse, TransferError> {
    let projects = ordered_projects(&request.export)?;
    let mut reports = Vec::with_capacity(projects.len());
    for project in &projects {
        let (counts, project_kept) = database
            .write(|db| async move {
                Ok(
                    import_project(&db, project, request.dry_run, request.replace)
                        .await?,
                )
            })
            .await
            .map_err(finish_error)?;
        reports.push(ProjectImport {
            project: project.project.slug.clone(),
            counts,
            written: !request.dry_run,
            project_kept,
        });
    }
    Ok(ImportResponse { projects: reports })
}

async fn export_project(
    db: &Surreal<Any>,
    project: &Project,
) -> Result<ProjectExport, TransferError> {
    let slug = project.slug.as_str();
    // `file` and `touches` are left out on purpose: the CLI derives them
    // from the tasks' scope and syncs them again before anything reads.
    let sql = concat!(
        "SELECT record::id(id) AS `key`, short AS id, project, slug, title, kind, status, \
         stage, priority, risk, grade, labels, assignee, parent, source, scope, body, \
         attempts, blocked_reason, approved ?? false AS approved, approved_scope, baseline, \
         created, updated, version, \
         '' AS goal, '' AS plan, '' AS acceptance, '' AS review, '' AS summary \
         FROM task WHERE project = $project ORDER BY id ASC;",
        "SELECT record::id(id) AS id, record::id(task) AS task, at, actor, kind, body, data \
         FROM task_event WHERE task.project = $project ORDER BY id ASC;",
        "SELECT record::id(`in`) AS in_key, record::id(out) AS out_key, kind \
         FROM task_link WHERE `in`.project = $project AND out.project = $project \
         ORDER BY `in` ASC, out ASC, kind ASC;",
        // `task` is optional: `record::id` refuses NONE.
        "SELECT record::id(id) AS id, project, subject, \
         (IF task = NONE THEN NONE ELSE record::id(task) END) AS task, \
         participants, status, created_by, created, updated \
         FROM thread WHERE project = $project ORDER BY id ASC;",
        "SELECT record::id(id) AS id, project, thread, `from`, `to`, kind, body, reply_to, created \
         FROM message WHERE project = $project ORDER BY id ASC;",
        "SELECT record::id(id) AS `key`, project, reader, thread, seen_at \
         FROM cursor WHERE project = $project ORDER BY id ASC;",
    );
    let mut response = db
        .query(sql)
        .bind(json!({ "project": slug }))
        .await
        .map_err(store_error)?
        .check()
        .map_err(store_error)?;
    let mut tasks = take::<specdev_api::export::TaskExport>(&mut response, 0)?;
    let mut events = take::<TaskEventExport>(&mut response, 1)?;
    let mut links = take::<TaskLinkExport>(&mut response, 2)?;
    let mut threads = take::<specdev_api::export::ThreadExport>(&mut response, 3)?;
    let mut messages =
        take::<specdev_api::export::MessageExport>(&mut response, 4)?;
    let mut cursors = take::<CursorExport>(&mut response, 5)?;
    tasks.sort_by(|a, b| a.key.cmp(&b.key));
    events.sort_by(|a, b| a.id.cmp(&b.id));
    links.sort_by(|a, b| {
        a.in_key
            .cmp(&b.in_key)
            .then_with(|| a.out_key.cmp(&b.out_key))
            .then_with(|| a.kind.as_str().cmp(b.kind.as_str()))
    });
    threads.sort_by(|a, b| a.id.cmp(&b.id));
    messages.sort_by(|a, b| a.id.cmp(&b.id));
    cursors.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(ProjectExport {
        project: project.clone(),
        tasks,
        task_events: events,
        task_links: links,
        threads,
        messages,
        cursors,
    })
}

fn take<T: DeserializeOwned>(
    response: &mut surrealdb::IndexedResults,
    index: usize,
) -> Result<Vec<T>, TransferError> {
    let rows: Vec<Value> = response.take(index).map_err(|error| {
        TransferError::Store(format!("could not read export rows: {error}"))
    })?;
    rows.into_iter()
        .map(|row| {
            serde_json::from_value(row).map_err(|error| {
                TransferError::Store(format!(
                    "an unreadable export row came from the store: {error}"
                ))
            })
        })
        .collect()
}

fn watermark(projects: &[ProjectExport]) -> i64 {
    projects
        .iter()
        .flat_map(|project| {
            std::iter::once(project.project.created)
                .chain(std::iter::once(project.project.updated))
                .chain(
                    project
                        .tasks
                        .iter()
                        .flat_map(|row| [row.task.created, row.task.updated]),
                )
                .chain(project.task_events.iter().map(|row| row.at))
                .chain(
                    project
                        .threads
                        .iter()
                        .flat_map(|row| [row.created, row.updated]),
                )
                .chain(project.messages.iter().map(|row| row.created))
                .chain(project.cursors.iter().map(|row| row.seen_at))
        })
        .max()
        .unwrap_or(0)
}

fn ordered_projects(export: &Export) -> Result<Vec<ProjectExport>, TransferError> {
    if export.format != FORMAT {
        return Err(TransferError::Format(export.format));
    }
    validate_export(export)?;
    let mut projects = export.projects.clone();
    projects.sort_by(|a, b| a.project.slug.cmp(&b.project.slug));
    for project in &mut projects {
        project.tasks.sort_by(|a, b| a.key.cmp(&b.key));
        project.task_events.sort_by(|a, b| a.id.cmp(&b.id));
        project.task_links.sort_by(|a, b| {
            a.in_key
                .cmp(&b.in_key)
                .then_with(|| a.out_key.cmp(&b.out_key))
                .then_with(|| a.kind.as_str().cmp(b.kind.as_str()))
        });
        project.threads.sort_by(|a, b| a.id.cmp(&b.id));
        project.messages.sort_by(|a, b| a.id.cmp(&b.id));
        project.cursors.sort_by(|a, b| a.key.cmp(&b.key));
    }
    Ok(projects)
}

fn validate_export(export: &Export) -> Result<(), TransferError> {
    let mut slugs = HashSet::new();
    for project in &export.projects {
        let slug = project.project.slug.as_str();
        if !valid_slug(slug) {
            return Err(invalid(format!("invalid project slug {slug:?}")));
        }
        if !slugs.insert(slug) {
            return Err(invalid(format!("project {slug:?} occurs more than once")));
        }
        validate_project(project)?;
    }
    Ok(())
}

fn validate_project(project: &ProjectExport) -> Result<(), TransferError> {
    let slug = project.project.slug.as_str();
    let mut task_keys = HashSet::new();
    let mut shorts = HashSet::new();
    let mut slugs = HashSet::new();
    for task in &project.tasks {
        key(task.key.as_str(), "task")?;
        if !task_keys.insert(task.key.as_str()) {
            return Err(invalid(format!(
                "project {slug:?}: task key {:?} occurs more than once",
                task.key
            )));
        }
        if !valid_task_id(&task.task.id) {
            return Err(invalid(format!(
                "project {slug:?}: task key {:?} has invalid short id {:?}",
                task.key, task.task.id
            )));
        }
        if !shorts.insert(task.task.id.as_str()) {
            return Err(invalid(format!(
                "project {slug:?}: task short id {:?} occurs more than once",
                task.task.id
            )));
        }
        if let Some(task_slug) = &task.task.slug {
            if !valid_task_slug(task_slug) {
                return Err(invalid(format!(
                    "project {slug:?}: task key {:?} has invalid slug {task_slug:?}",
                    task.key
                )));
            }
            if !slugs.insert(task_slug.as_str()) {
                return Err(invalid(format!(
                    "project {slug:?}: task slug {task_slug:?} occurs more than once"
                )));
            }
        }
        if task.task.project != slug {
            return Err(invalid(format!(
                "project {slug:?}: task key {:?} belongs to project {:?}",
                task.key, task.task.project
            )));
        }
    }

    let mut event_keys = HashSet::new();
    for event in &project.task_events {
        key(event.id.as_str(), "task event")?;
        if !event_keys.insert(event.id.as_str()) {
            return Err(invalid(format!(
                "project {slug:?}: task event key {:?} occurs more than once",
                event.id
            )));
        }
        if !task_keys.contains(event.task.as_str()) {
            return Err(invalid(format!(
                "project {slug:?}: task event {:?} names missing task key {:?}",
                event.id, event.task
            )));
        }
    }

    let mut links = HashSet::new();
    for link in &project.task_links {
        if !task_keys.contains(link.in_key.as_str())
            || !task_keys.contains(link.out_key.as_str())
        {
            return Err(invalid(format!(
                "project {slug:?}: task link {:?} -> {:?} names a missing task key",
                link.in_key, link.out_key
            )));
        }
        let identity = (
            link.in_key.as_str(),
            link.out_key.as_str(),
            link.kind.as_str(),
        );
        if !links.insert(identity) {
            return Err(invalid(format!(
                "project {slug:?}: task link {:?} -> {:?} ({}) occurs more than once",
                link.in_key, link.out_key, link.kind
            )));
        }
    }

    let mut thread_keys = HashSet::new();
    for thread in &project.threads {
        if !valid_mail_id('t', &thread.id) {
            return Err(invalid(format!(
                "project {slug:?}: invalid thread key {:?}",
                thread.id
            )));
        }
        if !thread_keys.insert(thread.id.as_str()) {
            return Err(invalid(format!(
                "project {slug:?}: thread key {:?} occurs more than once",
                thread.id
            )));
        }
        if thread.project != slug {
            return Err(invalid(format!(
                "project {slug:?}: thread {:?} belongs to project {:?}",
                thread.id, thread.project
            )));
        }
        if let Some(task) = &thread.task
            && !task_keys.contains(task.as_str())
        {
            return Err(invalid(format!(
                "project {slug:?}: thread {:?} names missing task key {:?}",
                thread.id, task
            )));
        }
    }

    let mut message_threads = HashMap::new();
    for message in &project.messages {
        if !valid_mail_id('m', &message.id) {
            return Err(invalid(format!(
                "project {slug:?}: invalid message key {:?}",
                message.id
            )));
        }
        if message_threads
            .insert(message.id.as_str(), message.thread.as_str())
            .is_some()
        {
            return Err(invalid(format!(
                "project {slug:?}: message key {:?} occurs more than once",
                message.id
            )));
        }
        if message.project != slug {
            return Err(invalid(format!(
                "project {slug:?}: message {:?} belongs to project {:?}",
                message.id, message.project
            )));
        }
        if !thread_keys.contains(message.thread.as_str()) {
            return Err(invalid(format!(
                "project {slug:?}: message {:?} names missing thread key {:?}",
                message.id, message.thread
            )));
        }
    }
    for message in &project.messages {
        if let Some(reply) = &message.reply_to
            && message_threads.get(reply.as_str()) != Some(&message.thread.as_str())
        {
            return Err(invalid(format!(
                "project {slug:?}: message {:?} replies to missing message {:?} in its thread",
                message.id, reply
            )));
        }
    }

    let mut cursor_keys = HashSet::new();
    let mut readers = HashSet::new();
    for cursor in &project.cursors {
        key(cursor.key.as_str(), "cursor")?;
        if !cursor_keys.insert(cursor.key.as_str()) {
            return Err(invalid(format!(
                "project {slug:?}: cursor key {:?} occurs more than once",
                cursor.key
            )));
        }
        if cursor.project != slug {
            return Err(invalid(format!(
                "project {slug:?}: cursor {:?} belongs to project {:?}",
                cursor.key, cursor.project
            )));
        }
        if !thread_keys.contains(cursor.thread.as_str()) {
            return Err(invalid(format!(
                "project {slug:?}: cursor {:?} names missing thread key {:?}",
                cursor.key, cursor.thread
            )));
        }
        if !readers.insert((cursor.reader.as_str(), cursor.thread.as_str())) {
            return Err(invalid(format!(
                "project {slug:?}: cursor for reader {:?} and thread {:?} occurs more than once",
                cursor.reader, cursor.thread
            )));
        }
    }
    Ok(())
}

fn key(value: &str, table: &str) -> Result<(), TransferError> {
    if value.is_empty() {
        Err(invalid(format!("a {table} record key is empty")))
    } else {
        Ok(())
    }
}

fn invalid(message: impl Into<String>) -> TransferError {
    TransferError::Invalid(message.into())
}

/// One project in one explicit transaction. Returns the counts of what the
/// import writes and whether the project record was kept: an existing record
/// is left as it is unless `replace` is set.
async fn import_project(
    db: &Surreal<Any>,
    project: &ProjectExport,
    dry_run: bool,
    replace: bool,
) -> Result<(ImportCounts, bool), TransferError> {
    let kept = preflight(db, project, replace).await?;
    let (sql, vars) = import_query(project, dry_run, replace, kept);
    let attempted = db.query(sql).bind(Value::Object(vars)).await;
    let response = match attempted {
        Ok(response) => response,
        Err(error) => {
            let _ = db.query("CANCEL").await;
            return Err(query_error(error));
        }
    };
    if let Err(error) = response.check() {
        if dry_run
            && error.to_string()
                == "The query was not executed due to a cancelled transaction"
        {
            return Ok(imported(project, kept));
        }
        let _ = db.query("CANCEL").await;
        return Err(query_error(error));
    }
    Ok(imported(project, kept))
}

/// The report of one imported project: its rows, and no project row when
/// the existing record was kept.
fn imported(project: &ProjectExport, kept: bool) -> (ImportCounts, bool) {
    let counts = ImportCounts {
        project: u64::from(!kept),
        ..project.counts()
    };
    (counts, kept)
}

/// Check exact keys before writing, plus the logical unique indexes whose
/// existing row may have a different key. Checks run under the database write
/// gate; the transaction still protects against another server racing us.
/// Returns whether the project record exists and is kept.
async fn preflight(
    db: &Surreal<Any>,
    project: &ProjectExport,
    replace: bool,
) -> Result<bool, TransferError> {
    let task_keys: Vec<&str> =
        project.tasks.iter().map(|row| row.key.as_str()).collect();
    let shorts: Vec<&str> = project
        .tasks
        .iter()
        .map(|row| row.task.id.as_str())
        .collect();
    let slugs: Vec<&str> = project
        .tasks
        .iter()
        .filter_map(|row| row.task.slug.as_deref())
        .collect();
    let in_keys: Vec<&str> = project
        .task_links
        .iter()
        .map(|row| row.in_key.as_str())
        .collect();
    let out_keys: Vec<&str> = project
        .task_links
        .iter()
        .map(|row| row.out_key.as_str())
        .collect();
    let readers: Vec<&str> = project
        .cursors
        .iter()
        .map(|row| row.reader.as_str())
        .collect();
    let cursor_threads: Vec<&str> = project
        .cursors
        .iter()
        .map(|row| row.thread.as_str())
        .collect();
    let vars = json!({
        "project": project.project.slug,
        "project_keys": [project.project.slug],
        "project_slugs": [project.project.slug],
        "task_keys": task_keys,
        "shorts": shorts,
        "slugs": slugs,
        "event_keys": project.task_events.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        "in_keys": in_keys,
        "out_keys": out_keys,
        "thread_keys": project.threads.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        "message_keys": project.messages.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        "cursor_keys": project.cursors.iter().map(|row| row.key.as_str()).collect::<Vec<_>>(),
        "readers": readers,
        "cursor_threads": cursor_threads,
    });
    // A project slug lives in these tables: the rename in project/surreal.rs moves them, so change both together.
    let sql = concat!(
        "SELECT record::id(id) AS `key`, slug FROM project \
         WHERE record::id(id) IN $project_keys OR slug IN $project_slugs;",
        "SELECT record::id(id) AS `key`, short FROM task \
         WHERE record::id(id) IN $task_keys;",
        "SELECT record::id(id) AS `key`, short FROM task \
         WHERE project = $project AND short IN $shorts;",
        "SELECT record::id(id) AS `key` FROM task_event \
         WHERE record::id(id) IN $event_keys;",
        "SELECT record::id(`in`) AS in_key, record::id(out) AS out_key, kind FROM task_link \
         WHERE record::id(`in`) IN $in_keys AND record::id(out) IN $out_keys;",
        "SELECT record::id(id) AS `key` FROM thread \
         WHERE record::id(id) IN $thread_keys;",
        "SELECT record::id(id) AS `key` FROM message \
         WHERE record::id(id) IN $message_keys;",
        "SELECT record::id(id) AS `key` FROM cursor \
         WHERE record::id(id) IN $cursor_keys;",
        "SELECT record::id(id) AS `key`, reader, thread FROM cursor \
         WHERE project = $project AND reader IN $readers AND thread IN $cursor_threads;",
        "SELECT record::id(id) AS `key`, slug FROM task \
         WHERE project = $project AND slug IN $slugs;",
    );
    let mut response = db
        .query(sql)
        .bind(vars)
        .await
        .map_err(store_error)?
        .check()
        .map_err(store_error)?;
    let projects: Vec<Value> = response.take(0).map_err(store_error)?;
    let tasks: Vec<Value> = response.take(1).map_err(store_error)?;
    let task_shorts: Vec<Value> = response.take(2).map_err(store_error)?;
    let events: Vec<Value> = response.take(3).map_err(store_error)?;
    let links: Vec<Value> = response.take(4).map_err(store_error)?;
    let threads: Vec<Value> = response.take(5).map_err(store_error)?;
    let messages: Vec<Value> = response.take(6).map_err(store_error)?;
    let cursors: Vec<Value> = response.take(7).map_err(store_error)?;
    let cursor_readers: Vec<Value> = response.take(8).map_err(store_error)?;
    let task_slugs: Vec<Value> = response.take(9).map_err(store_error)?;
    let slug = project.project.slug.as_str();

    // A project that exists already is kept as it is unless replace is set:
    // the operator may have made tasks in it on this machine already. Its
    // rows are still checked one by one below, against the rows already
    // there.
    let kept =
        !replace && projects.iter().any(|row| text(row, "key") == Some(slug));
    for row in &projects {
        if text(row, "slug") == Some(slug) && text(row, "key") != Some(slug) {
            return Err(TransferError::Conflict(format!(
                "project {slug:?}: project key {:?} already uses slug {slug:?}",
                text(row, "key").unwrap_or_default()
            )));
        }
    }
    if !replace {
        let existing: HashSet<&str> =
            tasks.iter().filter_map(|row| text(row, "key")).collect();
        for task in &project.tasks {
            if existing.contains(task.key.as_str()) {
                return Err(clash(slug, "task", &task.key));
            }
        }
        let existing: HashSet<&str> =
            events.iter().filter_map(|row| text(row, "key")).collect();
        for event in &project.task_events {
            if existing.contains(event.id.as_str()) {
                return Err(clash(slug, "task_event", &event.id));
            }
        }
        let existing: HashSet<(&str, &str, &str)> = links
            .iter()
            .filter_map(|row| {
                Some((
                    text(row, "in_key")?,
                    text(row, "out_key")?,
                    text(row, "kind")?,
                ))
            })
            .collect();
        for link in &project.task_links {
            let identity = (
                link.in_key.as_str(),
                link.out_key.as_str(),
                link.kind.as_str(),
            );
            if existing.contains(&identity) {
                return Err(clash(
                    slug,
                    "task_link",
                    &format!("{} -> {} ({})", link.in_key, link.out_key, link.kind),
                ));
            }
        }
        let existing: HashSet<&str> =
            threads.iter().filter_map(|row| text(row, "key")).collect();
        for thread in &project.threads {
            if existing.contains(thread.id.as_str()) {
                return Err(clash(slug, "thread", &thread.id));
            }
        }
        let existing: HashSet<&str> =
            messages.iter().filter_map(|row| text(row, "key")).collect();
        for message in &project.messages {
            if existing.contains(message.id.as_str()) {
                return Err(clash(slug, "message", &message.id));
            }
        }
        let existing: HashSet<&str> =
            cursors.iter().filter_map(|row| text(row, "key")).collect();
        for cursor in &project.cursors {
            if existing.contains(cursor.key.as_str()) {
                return Err(clash(slug, "cursor", &cursor.key));
            }
        }
    }

    for row in &task_shorts {
        let Some(short) = text(row, "short") else {
            continue;
        };
        let Some(task) = project.tasks.iter().find(|task| task.task.id == short)
        else {
            continue;
        };
        if text(row, "key") != Some(task.key.as_str()) {
            return Err(TransferError::Conflict(format!(
                "project {slug:?}: task key {:?} conflicts with existing task {:?} by short id {short:?}",
                task.key,
                text(row, "key").unwrap_or_default()
            )));
        }
    }
    for row in &task_slugs {
        let Some(task_slug) = text(row, "slug") else {
            continue;
        };
        let Some(task) = project
            .tasks
            .iter()
            .find(|task| task.task.slug.as_deref() == Some(task_slug))
        else {
            continue;
        };
        if text(row, "key") != Some(task.key.as_str()) {
            return Err(TransferError::Conflict(format!(
                "project {slug:?}: task key {:?} conflicts with existing task {:?} by slug {task_slug:?}",
                task.key,
                text(row, "key").unwrap_or_default()
            )));
        }
    }
    for row in &cursor_readers {
        let (Some(reader), Some(thread)) =
            (text(row, "reader"), text(row, "thread"))
        else {
            continue;
        };
        let Some(cursor) = project
            .cursors
            .iter()
            .find(|cursor| cursor.reader == reader && cursor.thread == thread)
        else {
            continue;
        };
        if text(row, "key") != Some(cursor.key.as_str()) {
            return Err(TransferError::Conflict(format!(
                "project {slug:?}: cursor key {:?} conflicts with existing cursor {:?} for reader {reader:?} and thread {thread:?}",
                cursor.key,
                text(row, "key").unwrap_or_default()
            )));
        }
    }
    Ok(kept)
}

fn text<'a>(row: &'a Value, field: &str) -> Option<&'a str> {
    row.get(field).and_then(Value::as_str)
}

fn clash(project: &str, table: &str, key: &str) -> TransferError {
    TransferError::Conflict(format!(
        "project {project:?}: {table} key {key:?} already exists; use replace to overwrite it"
    ))
}

/// The statements of one import. A kept project record is not written at
/// all: no statement touches it, so its metadata stays as it is.
fn import_query(
    project: &ProjectExport,
    dry_run: bool,
    replace: bool,
    kept: bool,
) -> (String, Map<String, Value>) {
    let mut sql = String::from("BEGIN;");
    let mut vars = Map::new();
    if !kept {
        push_project(&mut sql, &mut vars, "p", project, replace);
    }
    for (index, task) in project.tasks.iter().enumerate() {
        push_task(&mut sql, &mut vars, &format!("t{index}"), task, replace);
    }
    for (index, event) in project.task_events.iter().enumerate() {
        push_event(&mut sql, &mut vars, &format!("e{index}"), event, replace);
    }
    for (index, link) in project.task_links.iter().enumerate() {
        push_link(&mut sql, &mut vars, &format!("l{index}"), link, replace);
    }
    for (index, thread) in project.threads.iter().enumerate() {
        push_thread(&mut sql, &mut vars, &format!("h{index}"), thread, replace);
    }
    for (index, message) in project.messages.iter().enumerate() {
        push_message(&mut sql, &mut vars, &format!("m{index}"), message, replace);
    }
    for (index, cursor) in project.cursors.iter().enumerate() {
        push_cursor(&mut sql, &mut vars, &format!("c{index}"), cursor, replace);
    }
    sql.push_str(if dry_run { "CANCEL;" } else { "COMMIT;" });
    (sql, vars)
}

fn verb(replace: bool) -> &'static str {
    if replace { "UPSERT" } else { "CREATE" }
}

fn push_project(
    sql: &mut String,
    vars: &mut Map<String, Value>,
    prefix: &str,
    project: &ProjectExport,
    replace: bool,
) {
    let row = &project.project;
    let assignments = [
        assignment(vars, prefix, "slug", &row.slug),
        assignment(vars, prefix, "name", &row.name),
        assignment(vars, prefix, "description", &row.description),
        assignment(vars, prefix, "status", &row.status),
        option_assignment(vars, prefix, "remote", row.remote.as_ref()),
        assignment(vars, prefix, "created", &row.created),
        assignment(vars, prefix, "updated", &row.updated),
    ]
    .join(", ");
    sql.push_str(&format!(
        "{} type::record('project', ${prefix}_key) SET {assignments};",
        verb(replace)
    ));
    vars.insert(format!("{prefix}_key"), json!(row.slug));
}

fn push_task(
    sql: &mut String,
    vars: &mut Map<String, Value>,
    prefix: &str,
    row: &specdev_api::export::TaskExport,
    replace: bool,
) {
    let task = &row.task;
    let assignments = [
        assignment(vars, prefix, "short", &task.id),
        assignment(vars, prefix, "project", &task.project),
        option_assignment(vars, prefix, "slug", task.slug.as_ref()),
        assignment(vars, prefix, "title", &task.title),
        assignment(vars, prefix, "kind", &task.kind),
        assignment(vars, prefix, "status", &task.status),
        option_assignment(vars, prefix, "stage", task.stage.as_ref()),
        assignment(vars, prefix, "priority", &task.priority),
        assignment(vars, prefix, "risk", &task.risk),
        assignment(vars, prefix, "labels", &task.labels),
        option_assignment(vars, prefix, "assignee", task.assignee.as_ref()),
        option_assignment(vars, prefix, "parent", task.parent.as_ref()),
        option_assignment(vars, prefix, "source", task.source.as_ref()),
        assignment(vars, prefix, "scope", &task.scope),
        assignment(vars, prefix, "body", &task.body),
        option_assignment(vars, prefix, "grade", task.grade.as_ref()),
        assignment(vars, prefix, "attempts", &task.attempts),
        option_assignment(
            vars,
            prefix,
            "blocked_reason",
            task.blocked_reason.as_ref(),
        ),
        assignment(vars, prefix, "approved", &task.approved),
        assignment(vars, prefix, "approved_scope", &task.approved_scope),
        assignment(vars, prefix, "baseline", &task.baseline),
        assignment(vars, prefix, "created", &task.created),
        assignment(vars, prefix, "updated", &task.updated),
        assignment(vars, prefix, "version", &task.version),
    ]
    .join(", ");
    sql.push_str(&format!(
        "{} type::record('task', ${prefix}_key) SET {assignments};",
        verb(replace)
    ));
    vars.insert(format!("{prefix}_key"), json!(row.key));
}

fn push_event(
    sql: &mut String,
    vars: &mut Map<String, Value>,
    prefix: &str,
    row: &TaskEventExport,
    replace: bool,
) {
    let assignments = [
        format!("task = type::record('task', ${prefix}_task)"),
        assignment(vars, prefix, "at", &row.at),
        assignment(vars, prefix, "actor", &row.actor),
        assignment(vars, prefix, "kind", &row.kind),
        assignment(vars, prefix, "body", &row.body),
        value_assignment(vars, prefix, "data", &row.data),
    ]
    .join(", ");
    sql.push_str(&format!(
        "{} type::record('task_event', ${prefix}_key) SET {assignments};",
        verb(replace)
    ));
    vars.insert(format!("{prefix}_key"), json!(row.id));
    vars.insert(format!("{prefix}_task"), json!(row.task));
}

fn push_link(
    sql: &mut String,
    vars: &mut Map<String, Value>,
    prefix: &str,
    row: &TaskLinkExport,
    replace: bool,
) {
    vars.insert(format!("{prefix}_in"), json!(row.in_key));
    vars.insert(format!("{prefix}_out"), json!(row.out_key));
    vars.insert(format!("{prefix}_kind"), json!(row.kind));
    if replace {
        sql.push_str(&format!(
            "DELETE task_link WHERE `in` = type::record('task', ${prefix}_in) \
             AND out = type::record('task', ${prefix}_out) AND kind = ${prefix}_kind;"
        ));
    }
    sql.push_str(&format!(
        "LET ${prefix}_from = type::record('task', ${prefix}_in); \
         LET ${prefix}_to = type::record('task', ${prefix}_out); \
         RELATE ${prefix}_from->task_link->${prefix}_to SET kind = ${prefix}_kind;"
    ));
}

fn push_thread(
    sql: &mut String,
    vars: &mut Map<String, Value>,
    prefix: &str,
    row: &specdev_api::export::ThreadExport,
    replace: bool,
) {
    let task = match &row.task {
        Some(key) => {
            vars.insert(format!("{prefix}_task"), json!(key));
            format!("task = type::record('task', ${prefix}_task)")
        }
        None => "task = NONE".into(),
    };
    let assignments = [
        assignment(vars, prefix, "project", &row.project),
        assignment(vars, prefix, "subject", &row.subject),
        task,
        assignment(vars, prefix, "participants", &row.participants),
        assignment(vars, prefix, "status", &row.status),
        assignment(vars, prefix, "created_by", &row.created_by),
        assignment(vars, prefix, "created", &row.created),
        assignment(vars, prefix, "updated", &row.updated),
    ]
    .join(", ");
    sql.push_str(&format!(
        "{} type::record('thread', ${prefix}_key) SET {assignments};",
        verb(replace)
    ));
    vars.insert(format!("{prefix}_key"), json!(row.id));
}

fn push_message(
    sql: &mut String,
    vars: &mut Map<String, Value>,
    prefix: &str,
    row: &specdev_api::export::MessageExport,
    replace: bool,
) {
    let assignments = [
        assignment(vars, prefix, "project", &row.project),
        assignment(vars, prefix, "thread", &row.thread),
        assignment(vars, prefix, "from", &row.from),
        assignment(vars, prefix, "to", &row.to),
        assignment(vars, prefix, "kind", &row.kind),
        assignment(vars, prefix, "body", &row.body),
        option_assignment(vars, prefix, "reply_to", row.reply_to.as_ref()),
        assignment(vars, prefix, "created", &row.created),
    ]
    .join(", ");
    sql.push_str(&format!(
        "{} type::record('message', ${prefix}_key) SET {assignments};",
        verb(replace)
    ));
    vars.insert(format!("{prefix}_key"), json!(row.id));
}

fn push_cursor(
    sql: &mut String,
    vars: &mut Map<String, Value>,
    prefix: &str,
    row: &CursorExport,
    replace: bool,
) {
    let assignments = [
        assignment(vars, prefix, "project", &row.project),
        assignment(vars, prefix, "reader", &row.reader),
        assignment(vars, prefix, "thread", &row.thread),
        assignment(vars, prefix, "seen_at", &row.seen_at),
    ]
    .join(", ");
    sql.push_str(&format!(
        "{} type::record('cursor', ${prefix}_key) SET {assignments};",
        verb(replace)
    ));
    vars.insert(format!("{prefix}_key"), json!(row.key));
}

fn assignment<T: Serialize>(
    vars: &mut Map<String, Value>,
    prefix: &str,
    field: &str,
    value: &T,
) -> String {
    let name = format!("{prefix}_{field}");
    vars.insert(
        name.clone(),
        serde_json::to_value(value).expect("wire values serialize"),
    );
    let sql_field = if field == "from" { "`from`" } else { field };
    format!("{sql_field} = ${name}")
}

fn option_assignment<T: Serialize>(
    vars: &mut Map<String, Value>,
    prefix: &str,
    field: &str,
    value: Option<&T>,
) -> String {
    value.map_or_else(
        || format!("{field} = NONE"),
        |value| assignment(vars, prefix, field, value),
    )
}

fn value_assignment(
    vars: &mut Map<String, Value>,
    prefix: &str,
    field: &str,
    value: &Value,
) -> String {
    if value.is_null() {
        format!("{field} = NONE")
    } else {
        assignment(vars, prefix, field, value)
    }
}

fn query_error(error: surrealdb::Error) -> TransferError {
    let message = error.to_string();
    let lower = message.to_ascii_lowercase();
    if lower.contains("already exists") || lower.contains("already contain") {
        TransferError::Conflict(message)
    } else if lower.contains("assert") || lower.contains("schema") {
        TransferError::Invalid(message)
    } else {
        TransferError::Store(message)
    }
}

fn store_error(error: surrealdb::Error) -> TransferError {
    TransferError::Store(error.to_string())
}

fn finish<T>(result: Result<T, Refusal>) -> Result<T, TransferError> {
    match result {
        Ok(value) => Ok(value),
        Err(error) => Err(finish_error(error)),
    }
}

fn finish_error(error: Refusal) -> TransferError {
    match error {
        WriteError::Client(ClientError::Unconfigured) => {
            TransferError::Unconfigured
        }
        WriteError::Client(ClientError::Message(message)) => {
            TransferError::Store(message)
        }
        WriteError::Store(error) => TransferError::Store(error.to_string()),
        WriteError::Refused(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use specdev_api::project::{ProjectPatch, ProjectStatus};
    use specdev_api::routes::MessageKind;
    use specdev_api::task::{Kind, LinkKind as ApiLinkKind, Priority, Risk};

    use super::*;
    use crate::mail::{Caller, MailRepo, NewThread, Post, SurrealMail};
    use crate::project::{ProjectRepo, SurrealProjects};
    use crate::task::{SurrealTasks, TaskRepo};
    use crate::testkit::{memory_db, scenario};

    async fn store() -> (Surreal<Any>, Database) {
        let schema = format!(
            "{}\n{}\n{}",
            crate::testkit::PROJECT_SCHEMA,
            crate::testkit::MAIL_SCHEMA,
            crate::testkit::TASK_SCHEMA
        );
        let db = memory_db(&schema).await;
        let database = Database::memory(db.clone());
        (db, database)
    }

    async fn seed(db: &Surreal<Any>, slug: &str) {
        SurrealProjects::on(db.clone())
            .ensure(slug, slug)
            .await
            .unwrap();
        let tasks = SurrealTasks::on(db.clone());
        let caller = Caller {
            project: slug,
            name: "orch",
        };
        let first = tasks
            .create(
                slug,
                "orch",
                specdev_api::task::NewTask {
                    title: "First".into(),
                    slug: "first-task".into(),
                    kind: Kind::Feature,
                    priority: Priority::P2,
                    risk: Risk::Safe,
                    labels: vec!["api".into()],
                    parent: None,
                    source: None,
                    scope: vec!["crates/server".into()],
                    body: "First body".into(),
                    goal: String::new(),
                    plan: String::new(),
                    acceptance: String::new(),
                },
            )
            .await
            .unwrap();
        let second = tasks
            .create(
                slug,
                "orch",
                specdev_api::task::NewTask {
                    title: "Second".into(),
                    slug: "second-task".into(),
                    kind: Kind::Feature,
                    priority: Priority::P2,
                    risk: Risk::Safe,
                    labels: vec!["api".into()],
                    parent: None,
                    source: None,
                    scope: Vec::new(),
                    body: "Second body".into(),
                    goal: String::new(),
                    plan: String::new(),
                    acceptance: String::new(),
                },
            )
            .await
            .unwrap();
        tasks
            .link(
                slug,
                "orch",
                &first.id,
                specdev_api::task::LinkRequest {
                    version: first.version,
                    to: second.id.clone(),
                    kind: ApiLinkKind::Relates,
                    remove: false,
                },
            )
            .await
            .unwrap();
        let mail = SurrealMail::on(db.clone());
        let message = mail
            .create_thread(
                caller,
                NewThread {
                    to: "coder".into(),
                    subject: "Backup".into(),
                    task: Some(first.id),
                    kind: MessageKind::Prompt,
                    body: "Implement".into(),
                },
            )
            .await
            .unwrap();
        mail.post(
            caller,
            Post {
                thread: message.thread.clone(),
                to: "coder".into(),
                kind: MessageKind::Report,
                body: "Done".into(),
                reply_to: Some(message.id),
            },
        )
        .await
        .unwrap();
        mail.mark_seen(caller, &message.thread, message.created)
            .await
            .unwrap();
        // Most real threads carry no task (`thread.task` is optional).
        mail.create_thread(
            caller,
            NewThread {
                to: "coder".into(),
                subject: "No task".into(),
                task: None,
                kind: MessageKind::Note,
                body: "Untied".into(),
            },
        )
        .await
        .unwrap();
    }

    fn request(export: Export, dry_run: bool, replace: bool) -> ImportRequest {
        ImportRequest {
            export,
            dry_run,
            replace,
        }
    }

    /// One more task in a project, as the operator would make it.
    async fn create_task(
        db: &Surreal<Any>,
        slug: &str,
        task_slug: &str,
        title: &str,
    ) {
        SurrealTasks::on(db.clone())
            .create(
                slug,
                "orch",
                specdev_api::task::NewTask {
                    title: title.into(),
                    slug: task_slug.into(),
                    kind: Kind::Feature,
                    priority: Priority::P2,
                    risk: Risk::Safe,
                    labels: Vec::new(),
                    parent: None,
                    source: None,
                    scope: Vec::new(),
                    body: String::new(),
                    goal: String::new(),
                    plan: String::new(),
                    acceptance: String::new(),
                },
            )
            .await
            .unwrap();
    }

    /// How many records `table` holds.
    async fn count(db: &Surreal<Any>, table: &str) -> u64 {
        let mut response = db
            .query(format!("SELECT count() FROM {table} GROUP ALL"))
            .await
            .unwrap()
            .check()
            .unwrap();
        let rows: Vec<Value> = response.take(0).unwrap();
        rows.first()
            .and_then(|row| row["count"].as_u64())
            .unwrap_or(0)
    }

    /// The task → files graph is derived from scope, so a backup leaves it
    /// out: a restored project has no edges until the CLI syncs again, and
    /// importing once more over the same rows leaves what was rebuilt.
    #[test]
    fn a_round_trip_leaves_the_file_graph_out_until_the_next_sync() {
        scenario(async {
            let (source_db, source) = store().await;
            seed(&source_db, "alpha-one").await;
            let files = vec!["src/lib.rs".into(), "src/main.rs".into()];
            SurrealTasks::on(source_db.clone())
                .set_files("alpha-one", "orch", "first-task", files.clone())
                .await
                .unwrap();
            SurrealTasks::on(source_db.clone())
                .set_files(
                    "alpha-one",
                    "orch",
                    "second-task",
                    vec!["src/lib.rs".into()],
                )
                .await
                .unwrap();
            let backup = export_store(&source, None).await.unwrap();
            assert_eq!(backup.projects[0].counts().task, 2);
            let document = serde_json::to_string(&backup).unwrap();
            assert!(
                !document.contains("src/lib.rs"),
                "the graph is not in the backup: {document}"
            );

            let (target_db, target) = store().await;
            import_store(&target, &request(backup.clone(), false, false))
                .await
                .unwrap();
            assert_eq!(export_store(&target, None).await.unwrap(), backup);
            assert_eq!(
                (
                    count(&target_db, "file").await,
                    count(&target_db, "touches").await
                ),
                (0, 0)
            );
            let restored = SurrealTasks::on(target_db.clone());
            assert_eq!(
                restored
                    .files("alpha-one", "first-task")
                    .await
                    .unwrap()
                    .files,
                Vec::<String>::new()
            );
            assert!(
                restored
                    .conflicts("alpha-one", None)
                    .await
                    .unwrap()
                    .is_empty()
            );

            // The next sync rebuilds it, and a replace over the same rows
            // does not undo that.
            restored
                .set_files("alpha-one", "orch", "first-task", files.clone())
                .await
                .unwrap();
            restored
                .set_files(
                    "alpha-one",
                    "orch",
                    "second-task",
                    vec!["src/lib.rs".into()],
                )
                .await
                .unwrap();
            assert_eq!(
                restored
                    .files("alpha-one", "first-task")
                    .await
                    .unwrap()
                    .files,
                files
            );
            assert_eq!(
                restored.conflicts("alpha-one", None).await.unwrap().len(),
                1
            );
            import_store(&target, &request(backup, false, true))
                .await
                .unwrap();
            assert_eq!(
                restored
                    .files("alpha-one", "first-task")
                    .await
                    .unwrap()
                    .files,
                files
            );
        });
    }

    #[test]
    fn a_round_trip_preserves_two_projects_and_every_row() {
        scenario(async {
            let (source_db, source) = store().await;
            seed(&source_db, "alpha-one").await;
            seed(&source_db, "beta-two").await;
            let backup = export_store(&source, None).await.unwrap();
            assert_eq!(backup.projects.len(), 2);
            assert_eq!(backup.projects[0].counts().task, 2);
            assert!(
                backup.projects[0]
                    .tasks
                    .iter()
                    .any(|row| row.task.slug.as_deref() == Some("first-task"))
            );
            assert!(
                backup.projects[0]
                    .tasks
                    .iter()
                    .any(|row| row.task.slug.as_deref() == Some("second-task"))
            );
            assert_eq!(backup.projects[0].counts().task_event, 3);
            assert_eq!(backup.projects[0].counts().task_link, 1);
            assert_eq!(backup.projects[0].counts().thread, 2);
            assert_eq!(backup.projects[0].counts().message, 3);
            assert_eq!(backup.projects[0].counts().cursor, 1);

            let (_target_db, target) = store().await;
            let report =
                import_store(&target, &request(backup.clone(), false, false))
                    .await
                    .unwrap();
            assert!(report.projects.iter().all(|project| project.written));
            let restored = export_store(&target, None).await.unwrap();
            assert_eq!(restored, backup);
        });
    }

    #[test]
    fn a_key_clash_refuses_the_project_and_writes_nothing() {
        scenario(async {
            let (source_db, source) = store().await;
            seed(&source_db, "alpha-one").await;
            let backup = export_store(&source, None).await.unwrap();
            let task_key = backup.projects[0].tasks[0].key.clone();

            let (target_db, target) = store().await;
            SurrealProjects::on(target_db.clone())
                .ensure("occupied", "Occupied")
                .await
                .unwrap();
            target_db
                .query(
                    "CREATE type::record('task', $key) SET short = 'zzzz', project = 'occupied', \
                     title = 'Occupied', kind = 'feature', status = 'draft', priority = 'p2', \
                     risk = 'safe', labels = [], scope = [], body = '', created = 1, updated = 1, version = 1",
                )
                .bind(json!({ "key": task_key }))
                .await
                .unwrap()
                .check()
                .unwrap();
            let error = import_store(&target, &request(backup, false, false))
                .await
                .unwrap_err();
            assert!(matches!(error, TransferError::Conflict(_)), "{error}");
            assert!(error.to_string().contains(&task_key), "{error}");
            let after = export_store(&target, None).await.unwrap();
            assert_eq!(after.projects.len(), 1);
            assert_eq!(after.projects[0].project.slug, "occupied");
            assert_eq!(after.projects[0].tasks[0].task.title, "Occupied");
        });
    }

    #[test]
    fn replace_overwrites_records_and_recreates_missing_rows() {
        scenario(async {
            let (source_db, source) = store().await;
            seed(&source_db, "alpha-one").await;
            let backup = export_store(&source, None).await.unwrap();
            let task_key = backup.projects[0].tasks[0].key.clone();

            let (target_db, target) = store().await;
            import_store(&target, &request(backup.clone(), false, false))
                .await
                .unwrap();
            target_db
                .query(
                    "UPDATE type::record('task', $key) SET title = 'Old'; \
                     DELETE message WHERE project = 'alpha-one'",
                )
                .bind(json!({ "key": task_key }))
                .await
                .unwrap()
                .check()
                .unwrap();
            import_store(&target, &request(backup.clone(), false, true))
                .await
                .unwrap();
            assert_eq!(export_store(&target, None).await.unwrap(), backup);
        });
    }

    /// A project the target store has already is kept as it is: the import
    /// adds the backup's rows beside the ones already there and says so. A
    /// clash with one of those rows still refuses the whole project.
    #[test]
    fn an_existing_project_is_kept_and_the_backup_rows_join_what_is_there() {
        scenario(async {
            let (source_db, source) = store().await;
            seed(&source_db, "beta-two").await;
            let backup = export_store(&source, Some("beta-two")).await.unwrap();
            let imported = &backup.projects[0];
            assert_eq!(imported.project.name, "beta-two");
            assert_eq!(imported.counts().task, 2);

            // The other laptop: the same project, with metadata of its own
            // and a task made there.
            let (target_db, target) = store().await;
            let projects = SurrealProjects::on(target_db.clone());
            projects.ensure("beta-two", "Kept name").await.unwrap();
            projects
                .update(
                    "beta-two",
                    ProjectPatch {
                        name: None,
                        description: Some("Kept description".into()),
                        status: Some(ProjectStatus::Paused),
                        remote: None,
                    },
                )
                .await
                .unwrap();
            create_task(&target_db, "beta-two", "other-task", "Other task").await;
            let before = export_store(&target, Some("beta-two")).await.unwrap();
            let existing = &before.projects[0];
            assert_eq!(existing.project.name, "Kept name");
            assert_eq!(existing.project.status, ProjectStatus::Paused);
            assert_eq!(existing.tasks.len(), 1);
            assert_eq!(existing.counts().task_event, 1);

            // A dry run reports the kept project and writes nothing.
            let report =
                import_store(&target, &request(backup.clone(), true, false))
                    .await
                    .unwrap();
            assert!(report.projects[0].project_kept);
            assert!(!report.projects[0].written);
            assert_eq!(
                export_store(&target, Some("beta-two")).await.unwrap(),
                before
            );

            let report =
                import_store(&target, &request(backup.clone(), false, false))
                    .await
                    .unwrap();
            assert_eq!(report.projects.len(), 1);
            assert!(report.projects[0].project_kept, "{report:?}");
            assert!(report.projects[0].written);
            assert_eq!(report.projects[0].counts.project, 0);
            assert_eq!(report.projects[0].counts.task, 2);

            // Three tasks: the existing one as it was, the two imported as
            // exported; the project record is the one that was kept.
            let after = export_store(&target, Some("beta-two")).await.unwrap();
            let merged = &after.projects[0];
            assert_eq!(merged.project, existing.project, "metadata unchanged");
            assert_eq!(merged.tasks.len(), 3);
            assert!(merged.tasks.contains(&existing.tasks[0]), "{merged:?}");
            for task in &imported.tasks {
                assert!(merged.tasks.contains(task), "{task:?}");
            }
            assert_eq!(merged.counts().task_event, 4);
            assert_eq!(merged.counts().task_link, 1);
            assert_eq!(merged.counts().thread, 2);
            assert_eq!(merged.counts().message, 3);
            assert_eq!(merged.counts().cursor, 1);

            // A kept project with nothing in the backup changes nothing.
            let mut empty = backup.clone();
            let rows = &mut empty.projects[0];
            rows.tasks.clear();
            rows.task_events.clear();
            rows.task_links.clear();
            rows.threads.clear();
            rows.messages.clear();
            rows.cursors.clear();
            let report = import_store(&target, &request(empty, false, false))
                .await
                .unwrap();
            assert!(report.projects[0].project_kept);
            assert_eq!(report.projects[0].counts.task, 0);
            assert_eq!(
                export_store(&target, Some("beta-two")).await.unwrap(),
                after
            );

            // A short id the backup uses is taken by a task of the kept
            // project: refused by name, and nothing is written.
            let (clash_db, clash) = store().await;
            SurrealProjects::on(clash_db.clone())
                .ensure("beta-two", "Kept name")
                .await
                .unwrap();
            let short = imported.tasks[0].task.id.clone();
            clash_db
                .query(
                    "CREATE type::record('task', $key) SET short = $short, \
                     project = 'beta-two', title = 'Occupied', kind = 'feature', \
                     status = 'draft', priority = 'p2', risk = 'safe', labels = [], \
                     scope = [], body = '', created = 1, updated = 1, version = 1",
                )
                .bind(json!({ "key": "occupied-task", "short": short }))
                .await
                .unwrap()
                .check()
                .unwrap();
            let error = import_store(&clash, &request(backup, false, false))
                .await
                .unwrap_err();
            assert!(matches!(error, TransferError::Conflict(_)), "{error}");
            assert!(
                error.to_string().contains("by short id")
                    && error.to_string().contains(&short),
                "{error}"
            );
            let after = export_store(&clash, Some("beta-two")).await.unwrap();
            assert_eq!(after.projects[0].project.name, "Kept name");
            assert_eq!(after.projects[0].tasks.len(), 1);
            assert_eq!(after.projects[0].tasks[0].task.title, "Occupied");
        });
    }

    #[test]
    fn dry_run_validates_reports_counts_and_commits_nothing() {
        scenario(async {
            let (source_db, source) = store().await;
            seed(&source_db, "alpha-one").await;
            let mut backup = export_store(&source, None).await.unwrap();
            let expected = backup.projects[0].counts();
            let (_target_db, target) = store().await;
            let report =
                import_store(&target, &request(backup.clone(), true, false))
                    .await
                    .unwrap();
            assert_eq!(report.projects[0].counts, expected);
            assert!(!report.projects[0].written);
            assert!(
                export_store(&target, None)
                    .await
                    .unwrap()
                    .projects
                    .is_empty()
            );

            backup.projects[0].tasks[0].task.title.clear();
            assert!(
                import_store(&target, &request(backup, true, false))
                    .await
                    .is_err()
            );
            assert!(
                export_store(&target, None)
                    .await
                    .unwrap()
                    .projects
                    .is_empty()
            );
        });
    }

    #[test]
    fn export_is_ordered_and_repeated_serialization_is_identical() {
        scenario(async {
            let (db, database) = store().await;
            seed(&db, "zeta").await;
            seed(&db, "alpha").await;
            let first = export_store(&database, None).await.unwrap();
            let second = export_store(&database, None).await.unwrap();
            assert_eq!(first, second);
            assert_eq!(
                serde_json::to_vec(&first).unwrap(),
                serde_json::to_vec(&second).unwrap()
            );
            assert_eq!(
                first
                    .projects
                    .iter()
                    .map(|project| project.project.slug.as_str())
                    .collect::<Vec<_>>(),
                ["alpha", "zeta"]
            );
        });
    }

    #[test]
    fn validation_rejects_cross_project_references_before_writing() {
        scenario(async {
            let (db, database) = store().await;
            seed(&db, "alpha").await;
            let mut backup = export_store(&database, None).await.unwrap();
            backup.projects[0].threads[0].project = "other".into();
            let error = import_store(&database, &request(backup, false, false))
                .await
                .unwrap_err();
            assert!(matches!(error, TransferError::Invalid(_)), "{error}");
            assert_eq!(
                SurrealProjects::on(db.clone())
                    .get("alpha")
                    .await
                    .unwrap()
                    .status,
                ProjectStatus::Active
            );
        });
    }

    #[test]
    fn an_unconfigured_transfer_names_the_store_settings() {
        let database = Database::unconfigured();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            assert!(matches!(
                export_store(&database, None).await,
                Err(TransferError::Unconfigured)
            ));
        });
    }
}

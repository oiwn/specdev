//! Stored tasks: their records, history, links, and the files they plan to
//! change. [`TaskRepo`] is the closed set of task operations; routes reach
//! the store only through it, and every write is one transaction. [`surreal`]
//! is the only implementation and the only place that writes SurrealQL for
//! tasks.
//!
//! Task ids are short and project-scoped. Validation happens here, before
//! an id reaches a statement or a value reaches the store.

// The HTTP routes wire this repository into the server.

mod surreal;

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use specdev_api::pipeline::{self, Position};
use specdev_api::routes;
use specdev_api::task::{
    ApproveRequest, CommentRequest, Conflict, FilesReply, Link, LinkRequest,
    ListQuery, MAX_BODY, MAX_COMMENT, MAX_FILE_PATH, MAX_FILES, MAX_TITLE,
    MoveRequest, NewTask, ScopeRequest, SetRequest, Stage, Status, Task, TaskEvent,
    TaskPatch, valid_file_path, valid_task_id, valid_task_slug,
};

// Re-exported for the HTTP repository wiring.
pub use surreal::SurrealTasks;

/// Longest free-text implementation grade, in characters.
const MAX_GRADE: usize = 32;
/// Longest project-relative path in an implementation scope, in characters.
const MAX_SCOPE_PATH: usize = 512;

/// A boxed future: the repository is used as `dyn TaskRepo`, so its
/// operations return boxed futures instead of `async fn`.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Why a task operation failed. `NotFound` also covers a task in another
/// project, so a caller learns nothing about records outside its project.
#[derive(Debug, thiserror::Error)]
pub enum TaskError {
    #[error("{0}")]
    NotFound(String),
    /// The request breaks a length, name, id, or field rule.
    #[error("{0}")]
    Invalid(String),
    /// A mutation named a version that is no longer current.
    #[error(
        "task version conflict: current version {current}; reload it and retry"
    )]
    Conflict { current: u64 },
    #[error("{0}")]
    NotClosed(String),
    #[error(
        "the task store is unconfigured: set SURREALDB_HOST, SURREALDB_NAMESPACE, SURREALDB_NAME, SURREALDB_USER, and SURREALDB_PASSWORD in .env (docs/server.md)"
    )]
    Unconfigured,
    #[error("the task store failed: {0}")]
    Store(String),
}

/// One task and its directed links. A full read has every serialized `Task`
/// field in `task`; a projected read has only the requested fields there.
///
/// `TaskView` in the API has a complete `Task`, which cannot represent a
/// field projection. This repository view therefore keeps the selected
/// fields as a JSON object while `links` stays typed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskView {
    pub task: Map<String, Value>,
    pub links: Vec<Link>,
}

/// The closed set of task operations. Every mutation names the version it
/// read except comments, which append history and only advance `updated`.
/// Every `id` argument accepts a short id or a slug within `project`.
pub trait TaskRepo: Send + Sync {
    /// Create a draft task and its `created` event in one transaction.
    fn create<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        new: NewTask,
    ) -> BoxFuture<'a, Result<Task, TaskError>>;

    /// One task and its links. `fields` limits the keys in the returned task
    /// object; names are API field names, including `id` for the short id.
    fn get<'a>(
        &'a self,
        project: &'a str,
        id: &'a str,
        fields: Option<&'a [String]>,
    ) -> BoxFuture<'a, Result<TaskView, TaskError>>;

    /// Tasks in one project, newest update first. Filters are combined with
    /// AND; `updated_since` means strictly newer than the supplied time.
    fn list<'a>(
        &'a self,
        project: &'a str,
        query: ListQuery,
    ) -> BoxFuture<'a, Result<Vec<Task>, TaskError>>;

    /// Apply the fields present in `patch`, if `version` is current.
    fn update_fields<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: SetRequest,
    ) -> BoxFuture<'a, Result<Task, TaskError>>;

    /// Delete a closed task, its history, and its links at the given version.
    fn delete<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        version: u64,
    ) -> BoxFuture<'a, Result<String, TaskError>>;

    /// Mark a draft approved, if `version` is current. Approving again is a
    /// no-op write that still bumps the version.
    fn approve<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: ApproveRequest,
    ) -> BoxFuture<'a, Result<Task, TaskError>>;

    /// Add and remove implementation paths with a reason, if `version` is
    /// current. The approved scope is left unchanged.
    fn change_scope<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: ScopeRequest,
    ) -> BoxFuture<'a, Result<Task, TaskError>>;

    /// Change status and stage, if `version` is current. A stage is valid
    /// only while the task is in progress.
    fn transition<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: MoveRequest,
    ) -> BoxFuture<'a, Result<Task, TaskError>>;

    /// Append a comment-like event and advance `updated`, not `version`.
    fn comment<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: CommentRequest,
    ) -> BoxFuture<'a, Result<TaskEvent, TaskError>>;

    /// The task's history, oldest first.
    fn events<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<TaskEvent>, TaskError>>;

    /// Add or remove a directed link, if the source's `version` is current.
    fn link<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        request: LinkRequest,
    ) -> BoxFuture<'a, Result<Task, TaskError>>;

    /// Replace the files the task plans to change with the whole set in
    /// `files`, in one transaction. The set carries no version, so a later
    /// sync replaces an earlier one; neither `version` nor `updated` moves,
    /// and no event is written, since the CLI syncs before it reads.
    fn set_files<'a>(
        &'a self,
        project: &'a str,
        actor: &'a str,
        id: &'a str,
        files: Vec<String>,
    ) -> BoxFuture<'a, Result<FilesReply, TaskError>>;

    /// The files the task plans to change, as stored: distinct and sorted.
    fn files<'a>(
        &'a self,
        project: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, Result<FilesReply, TaskError>>;

    /// Every pair of the project's tasks that are neither done nor dropped
    /// and plan to change the same file. `a` is the lower short id; the
    /// pairs are ordered by `a`, then `b`. With `task`, only the pairs that
    /// include it.
    fn conflicts<'a>(
        &'a self,
        project: &'a str,
        task: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Conflict>, TaskError>>;
}

/// Slugs a static route shadows. `/tasks/conflicts` is the conflicts read,
/// so `GET /tasks/conflicts` could never address a task of that slug.
const ROUTE_SLUGS: &[&str] = &["conflicts"];

/// Field names accepted by a projected [`TaskRepo::get`].
pub(crate) const TASK_FIELDS: &[&str] = &[
    "id",
    "project",
    "slug",
    "title",
    "kind",
    "status",
    "stage",
    "priority",
    "risk",
    "grade",
    "labels",
    "assignee",
    "parent",
    "source",
    "scope",
    "body",
    "goal",
    "plan",
    "acceptance",
    "review",
    "summary",
    "attempts",
    "blocked_reason",
    "approved",
    "approved_scope",
    "baseline",
    "created",
    "updated",
    "version",
];

/// Draw a four-character base32 task id from the mailbox's generator. Its
/// first character is a mail prefix; the base32 tail is the task id.
pub(crate) fn next_task_id(ids: &dyn crate::mail::Ids) -> String {
    ids.next('t').chars().skip(1).take(4).collect()
}

/// "Not found" for malformed ids and records outside this project.
pub(crate) fn hidden(id: &str) -> TaskError {
    TaskError::NotFound(format!("no such task: {id}"))
}

pub(crate) fn check_task_id(id: &str) -> Result<(), TaskError> {
    if valid_task_id(id) {
        Ok(())
    } else {
        Err(hidden(id))
    }
}

pub(crate) fn check_name(name: &str, what: &str) -> Result<(), TaskError> {
    if routes::valid_agent(name) {
        Ok(())
    } else {
        Err(TaskError::Invalid(format!(
            "{what} is not a valid agent name ({name:?}): names match [a-z0-9-]{{1,32}}"
        )))
    }
}

fn check_text(text: &str, what: &str, maximum: usize) -> Result<(), TaskError> {
    let chars = text.chars().count();
    if chars > maximum {
        Err(TaskError::Invalid(format!(
            "{what} is {chars} characters; the maximum is {maximum}"
        )))
    } else {
        Ok(())
    }
}

fn check_title(title: &str) -> Result<(), TaskError> {
    if title.is_empty() {
        return Err(TaskError::Invalid("the title is empty".into()));
    }
    check_text(title, "the title", MAX_TITLE)
}

fn check_task_slug(slug: &str) -> Result<(), TaskError> {
    if ROUTE_SLUGS.contains(&slug) {
        return Err(TaskError::Invalid(format!(
            "invalid task slug {slug:?}: /tasks/{slug} is a route, so the task could never be addressed by its slug; expected 5–40 lowercase letters, digits, or single hyphens"
        )));
    }
    if valid_task_slug(slug) {
        Ok(())
    } else {
        Err(TaskError::Invalid(format!(
            "invalid task slug {slug:?}: expected 5–40 lowercase letters, digits, or single hyphens"
        )))
    }
}

fn check_parent_id(parent: &str) -> Result<(), TaskError> {
    if valid_task_id(parent) {
        Ok(())
    } else {
        Err(TaskError::Invalid(format!(
            "the parent is not a valid task id ({parent:?}): ids are four lowercase base32 characters"
        )))
    }
}

fn check_labels(labels: &[String]) -> Result<(), TaskError> {
    for label in labels {
        check_name(label, "a label")?;
    }
    Ok(())
}

/// Everything a new task needs checked before a record is written.
pub(crate) fn check_new_task(actor: &str, new: &NewTask) -> Result<(), TaskError> {
    check_name(actor, "the caller")?;
    check_title(&new.title)?;
    check_task_slug(&new.slug)?;
    check_labels(&new.labels)?;
    if let Some(parent) = &new.parent {
        check_parent_id(parent)?;
    }
    check_text(&new.body, "the task body", MAX_BODY)
}

/// Names of the fields a patch changes, in API field order.
pub(crate) fn patch_fields(patch: &TaskPatch) -> Vec<String> {
    let mut fields = Vec::new();
    if patch.slug.is_some() {
        fields.push("slug".into());
    }
    if patch.title.is_some() {
        fields.push("title".into());
    }
    if patch.kind.is_some() {
        fields.push("kind".into());
    }
    if patch.priority.is_some() {
        fields.push("priority".into());
    }
    if patch.risk.is_some() {
        fields.push("risk".into());
    }
    if patch.grade.is_some() {
        fields.push("grade".into());
    }
    if patch.labels.is_some() {
        fields.push("labels".into());
    }
    if patch.assignee.is_some() {
        fields.push("assignee".into());
    }
    if patch.parent.is_some() {
        fields.push("parent".into());
    }
    if patch.source.is_some() {
        fields.push("source".into());
    }
    if patch.scope.is_some() {
        fields.push("scope".into());
    }
    if patch.body.is_some() {
        fields.push("body".into());
    }
    fields
}

/// Validate a versioned field patch before connecting to the store.
pub(crate) fn check_set(
    actor: &str,
    request: &SetRequest,
) -> Result<(), TaskError> {
    check_name(actor, "the caller")?;
    if patch_fields(&request.patch).is_empty() {
        return Err(TaskError::Invalid("the patch is empty".into()));
    }
    let patch = &request.patch;
    if let Some(slug) = &patch.slug {
        check_task_slug(slug)?;
    }
    if let Some(title) = &patch.title {
        check_title(title)?;
    }
    if let Some(labels) = &patch.labels {
        check_labels(labels)?;
    }
    if let Some(assignee) = &patch.assignee {
        check_name(assignee, "the assignee")?;
    }
    if let Some(parent) = &patch.parent {
        check_parent_id(parent)?;
    }
    if let Some(grade) = &patch.grade {
        check_text(grade, "the grade", MAX_GRADE)?;
    }
    if let Some(body) = &patch.body {
        check_text(body, "the task body", MAX_BODY)?;
    }
    Ok(())
}

/// Validate a draft approval before connecting to the store.
pub(crate) fn check_approve(actor: &str) -> Result<(), TaskError> {
    check_name(actor, "the caller")
}

fn check_scope_path(path: &str) -> Result<(), TaskError> {
    check_text(path, "a scope path", MAX_SCOPE_PATH)?;
    specdev_api::paths::relative(path)
        .map(|_| ())
        .map_err(|error| {
            TaskError::Invalid(format!("invalid scope path {path:?}: {error}"))
        })
}

/// Validate a scope change before connecting to the store. Membership checks
/// need the current task and happen in the transaction.
pub(crate) fn check_scope_request(
    actor: &str,
    request: &ScopeRequest,
) -> Result<(), TaskError> {
    check_name(actor, "the caller")?;
    if request.add.is_empty() && request.remove.is_empty() {
        return Err(TaskError::Invalid(
            "a scope change needs at least one path to add or remove".into(),
        ));
    }
    if request.reason.trim().is_empty() {
        return Err(TaskError::Invalid("the scope reason is empty".into()));
    }
    check_text(&request.reason, "the scope reason", MAX_COMMENT)?;
    for path in request.add.iter().chain(&request.remove) {
        check_scope_path(path)?;
    }
    Ok(())
}

/// Validate the parts of a move that do not need the stored task.
pub(crate) fn check_move(
    actor: &str,
    request: &MoveRequest,
) -> Result<(), TaskError> {
    check_name(actor, "the caller")?;
    if request.stage.is_some() && request.status != Status::InProgress {
        return Err(TaskError::Invalid(
            "a stage is valid only while the task is in progress".into(),
        ));
    }
    if matches!(request.status, Status::Blocked | Status::Dropped) {
        let reason = request.reason.as_deref().unwrap_or_default();
        if reason.trim().is_empty() {
            return Err(TaskError::Invalid(format!(
                "moving a task to {} needs a non-empty reason",
                request.status
            )));
        }
        check_text(reason, "the move reason", MAX_COMMENT)?;
    }
    // The overlap reason is optional; given, it has to say something.
    if let Some(reason) = request.overlap_reason.as_deref() {
        if reason.trim().is_empty() {
            return Err(TaskError::Invalid("the overlap reason is empty".into()));
        }
        check_text(reason, "the overlap reason", MAX_COMMENT)?;
    }
    Ok(())
}

/// Validate a task's whole file set before connecting to the store. Says
/// which path is wrong where [`specdev_api::task::valid_files`] only says
/// yes or no; the two agree on every set.
pub(crate) fn check_files(files: &[String]) -> Result<(), TaskError> {
    if files.len() > MAX_FILES {
        return Err(TaskError::Invalid(format!(
            "the task names {} files; the maximum is {MAX_FILES}",
            files.len()
        )));
    }
    let mut seen = HashSet::with_capacity(files.len());
    for path in files {
        if !valid_file_path(path) {
            return Err(TaskError::Invalid(format!(
                "invalid file path {path:?}: expected a project-relative path whose segments are none of them empty, `.`, or `..`, at most {MAX_FILE_PATH} characters"
            )));
        }
        if !seen.insert(path.as_str()) {
            return Err(TaskError::Invalid(format!(
                "the file path {path:?} occurs more than once"
            )));
        }
    }
    Ok(())
}

fn is_open(status: Status) -> bool {
    matches!(
        status,
        Status::Draft | Status::Ready | Status::InProgress | Status::Approval
    )
}

pub(crate) fn check_approval_status(current: &Task) -> Result<(), TaskError> {
    if current.status == Status::Draft {
        Ok(())
    } else {
        Err(TaskError::Invalid(format!(
            "only a draft can be approved; the task is {}",
            current.status
        )))
    }
}

pub(crate) fn check_scope_status(current: &Task) -> Result<(), TaskError> {
    if is_open(current.status) {
        Ok(())
    } else {
        Err(TaskError::Invalid(format!(
            "only an open task's scope can change; the task is {}",
            current.status
        )))
    }
}

/// Every legal target, including the block and drop decisions outside the
/// ordinary advance pipeline.
fn legal_targets(from: Position) -> Vec<Position> {
    let mut targets = pipeline::targets(from);
    if is_open(from.status) {
        targets.push(Position {
            status: Status::Blocked,
            stage: None,
        });
    }
    if is_open(from.status) || from.status == Status::Blocked {
        targets.push(Position {
            status: Status::Dropped,
            stage: None,
        });
    }
    targets
}

/// Validate a move against the task's current position and approval state.
pub(crate) fn check_transition(
    current: &Task,
    request: &MoveRequest,
) -> Result<(), TaskError> {
    let from = Position {
        status: current.status,
        stage: current.stage,
    };
    let to = Position {
        status: request.status,
        stage: request.stage,
    };
    let decision = (request.status == Status::Blocked && is_open(from.status))
        || (request.status == Status::Dropped
            && (is_open(from.status) || from.status == Status::Blocked));
    if !pipeline::is_legal(from, to) && !decision {
        let targets = legal_targets(from)
            .iter()
            .map(|target| position(target.status, target.stage))
            .collect::<Vec<_>>();
        let listed = if targets.is_empty() {
            "none".to_string()
        } else {
            targets.join(", ")
        };
        return Err(TaskError::Invalid(format!(
            "illegal task move from {from} to {to}; legal targets: {listed}"
        )));
    }
    if from.status == Status::Draft
        && to.status == Status::Ready
        && !current.approved
    {
        return Err(TaskError::Invalid(
            "a draft needs approval before it can move to ready".into(),
        ));
    }
    Ok(())
}

/// Validate a human-readable timeline entry.
pub(crate) fn check_comment(
    actor: &str,
    request: &CommentRequest,
) -> Result<(), TaskError> {
    check_name(actor, "the caller")?;
    if !request.kind.is_comment() {
        return Err(TaskError::Invalid(format!(
            "{} is not a comment-like event kind",
            request.kind
        )));
    }
    let chars = request.body.chars().count();
    if chars == 0 {
        return Err(TaskError::Invalid("the comment body is empty".into()));
    }
    check_text(&request.body, "the comment body", MAX_COMMENT)
}

/// Validate a link request before either task is loaded. Self-links are
/// checked after the source resolves to its canonical short id.
pub(crate) fn check_link_request(request: &LinkRequest) -> Result<(), TaskError> {
    check_task_id(&request.to)
}

/// A task's position for transition history and telemetry.
pub(crate) fn position(status: Status, stage: Option<Stage>) -> String {
    match stage {
        Some(stage) => format!("{status}/{stage}"),
        None => status.to_string(),
    }
}

/// Validate list filters before connecting to the store.
pub(crate) fn check_list(query: &ListQuery) -> Result<(), TaskError> {
    if let Some(label) = &query.label {
        check_name(label, "the label filter")?;
    }
    if let Some(assignee) = &query.assignee {
        check_name(assignee, "the assignee filter")?;
    }
    Ok(())
}

/// Validate a projection against the API's closed field vocabulary.
pub(crate) fn check_fields(fields: &[String]) -> Result<(), TaskError> {
    for field in fields {
        if !TASK_FIELDS.contains(&field.as_str()) {
            return Err(TaskError::Invalid(format!(
                "unknown task field {field:?}"
            )));
        }
    }
    Ok(())
}

/// The API record a successful create returns.
pub(crate) fn task_record(
    project: &str,
    id: &str,
    new: &NewTask,
    now: i64,
) -> Task {
    Task {
        id: id.into(),
        project: project.into(),
        slug: Some(new.slug.clone()),
        title: new.title.clone(),
        kind: new.kind,
        status: Status::Draft,
        stage: None,
        priority: new.priority,
        risk: new.risk,
        grade: None,
        labels: new.labels.clone(),
        assignee: None,
        parent: new.parent.clone(),
        source: new.source.clone(),
        scope: new.scope.clone(),
        body: new.body.clone(),
        goal: String::new(),
        plan: String::new(),
        acceptance: String::new(),
        review: String::new(),
        summary: String::new(),
        attempts: 0,
        blocked_reason: None,
        approved: false,
        approved_scope: Vec::new(),
        baseline: Vec::new(),
        created: now,
        updated: now,
        version: 1,
    }
}

/// A typed task as the JSON object used by a full or projected view.
pub(crate) fn task_map(task: Task) -> Result<Map<String, Value>, TaskError> {
    let value = serde_json::to_value(task).map_err(unreadable)?;
    value
        .as_object()
        .cloned()
        .ok_or_else(|| unreadable("a task did not serialize as an object"))
}

/// Keep only the requested fields. Optional fields omitted by `Task` stay
/// omitted rather than becoming null.
pub(crate) fn project_task(
    task: Map<String, Value>,
    fields: Option<&[String]>,
) -> Map<String, Value> {
    match fields {
        None => task,
        Some(fields) => task
            .into_iter()
            .filter(|(name, _)| fields.iter().any(|field| field == name))
            .collect(),
    }
}

/// A full repository view as the typed task the transition route records as
/// its origin. A projected view cannot be converted this way.
pub(crate) fn task_from_view(view: TaskView) -> Result<Task, TaskError> {
    serde_json::from_value(Value::Object(view.task)).map_err(unreadable)
}

fn unreadable(error: impl std::fmt::Display) -> TaskError {
    TaskError::Store(format!("an unreadable row came from the store: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::RandomIds;
    use specdev_api::task::{Kind, MAX_FILE_PATH, MAX_FILES, valid_files};

    fn new() -> NewTask {
        NewTask {
            title: "Store tasks".into(),
            slug: "store-tasks".into(),
            kind: Kind::Feature,
            priority: specdev_api::task::Priority::P1,
            risk: specdev_api::task::Risk::Safe,
            labels: vec!["api".into()],
            parent: Some("a234".into()),
            source: Some("specs/tracks/task-store.md".into()),
            scope: vec!["crates/server".into()],
            body: "# Store tasks\n".into(),
            goal: "One repository.".into(),
            plan: "Copy the mailbox patterns.".into(),
            acceptance: "The scenarios pass.".into(),
        }
    }

    /// `/tasks/conflicts` is a route, so it can address no task: the slug
    /// is refused on create and on set, and the refusal says why.
    #[test]
    fn a_route_name_under_tasks_is_no_task_slug() {
        let refused = check_task_slug("conflicts").unwrap_err();
        assert_eq!(
            refused.to_string(),
            "invalid task slug \"conflicts\": /tasks/conflicts is a route, so the task could never be addressed by its slug; expected 5–40 lowercase letters, digits, or single hyphens"
        );
        for slug in [
            "conflict",
            "conflicts-task",
            "task-conflicts",
            "files",
            "events",
        ] {
            check_task_slug(slug).unwrap();
        }
        assert!(matches!(
            check_new_task(
                "orch",
                &NewTask {
                    slug: "conflicts".into(),
                    ..new()
                }
            ),
            Err(TaskError::Invalid(_))
        ));
        assert!(matches!(
            check_set(
                "orch",
                &SetRequest {
                    intent: None,
                    version: 1,
                    patch: TaskPatch {
                        slug: Some("conflicts".into()),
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
            ),
            Err(TaskError::Invalid(_))
        ));
    }

    /// A file set is refused with the reason it was refused, and agrees with
    /// the API's yes-or-no on every shape. An overlap reason is optional;
    /// given, it has to say something.
    #[test]
    fn file_sets_and_overlap_reasons_are_checked_before_the_store() {
        let set = |paths: &[&str]| -> Vec<String> {
            paths.iter().map(|path| path.to_string()).collect()
        };
        let longest = format!("a/{}", "b".repeat(MAX_FILE_PATH - 2));
        let mut over = longest.clone();
        over.push('c');
        let too_many: Vec<String> =
            (0..=MAX_FILES).map(|n| format!("src/{n}.rs")).collect();
        let most: Vec<String> =
            (0..MAX_FILES).map(|n| format!("src/{n}.rs")).collect();
        for (files, valid) in [
            (set(&[]), true),
            (set(&["b.rs", "a.rs"]), true),
            (vec![longest], true),
            (most, true),
            (set(&["a.rs", "a.rs"]), false),
            (set(&["a.rs", "/b.rs"]), false),
            (set(&["a.rs", "b/../c.rs"]), false),
            (set(&[""]), false),
            (set(&["./a.rs"]), false),
            (set(&["a//rs"]), false),
            (vec![over], false),
            (too_many.clone(), false),
        ] {
            assert_eq!(check_files(&files).is_ok(), valid, "{files:?}");
            assert_eq!(
                check_files(&files).is_ok(),
                valid_files(&files),
                "{files:?}"
            );
        }
        let refused =
            |files: Vec<String>| check_files(&files).unwrap_err().to_string();
        assert_eq!(
            refused(set(&["a.rs", "a.rs"])),
            "the file path \"a.rs\" occurs more than once"
        );
        assert_eq!(
            refused(set(&["ok.rs", "/b.rs"])),
            "invalid file path \"/b.rs\": expected a project-relative path whose segments are none of them empty, `.`, or `..`, at most 1024 characters"
        );
        assert_eq!(
            refused(too_many),
            format!(
                "the task names {} files; the maximum is {MAX_FILES}",
                MAX_FILES + 1
            )
        );

        let moving = |reason: Option<&str>| MoveRequest {
            version: 1,
            status: Status::InProgress,
            stage: Some(Stage::Implement),
            reason: None,
            max_attempts: None,
            baseline: None,
            max_in_progress: None,
            overlap_reason: reason.map(str::to_string),
        };
        check_move("orch", &moving(None)).unwrap();
        check_move("orch", &moving(Some("the edits do not meet"))).unwrap();
        assert_eq!(
            check_move("orch", &moving(Some(" \n")))
                .unwrap_err()
                .to_string(),
            "the overlap reason is empty"
        );
        let long = "é".repeat(MAX_COMMENT + 1);
        assert!(matches!(
            check_move("orch", &moving(Some(&long))),
            Err(TaskError::Invalid(_))
        ));
    }

    #[test]
    fn task_ids_reuse_the_base32_generator() {
        let ids = RandomIds::new();
        let drawn: std::collections::HashSet<String> =
            (0..500).map(|_| next_task_id(&ids)).collect();
        assert!(drawn.iter().all(|id| valid_task_id(id)));
        assert!(drawn.len() >= 490, "only {} different ids", drawn.len());
    }

    #[test]
    fn validation_counts_characters_and_checks_names_and_parent_ids() {
        let ids = RandomIds::new();
        check_new_task("worker-1", &new()).unwrap();
        check_new_task(
            "orch",
            &NewTask {
                title: "é".repeat(MAX_TITLE),
                body: "é".repeat(MAX_BODY),
                ..new()
            },
        )
        .unwrap();

        for invalid in [
            NewTask {
                title: String::new(),
                ..new()
            },
            NewTask {
                title: "é".repeat(MAX_TITLE + 1),
                ..new()
            },
            NewTask {
                body: "é".repeat(MAX_BODY + 1),
                ..new()
            },
            NewTask {
                labels: vec!["Bad Label".into()],
                ..new()
            },
            NewTask {
                parent: Some("a238".into()),
                ..new()
            },
        ] {
            assert!(matches!(
                check_new_task("orch", &invalid),
                Err(TaskError::Invalid(_))
            ));
        }
        assert!(matches!(
            check_new_task("Bad Actor", &new()),
            Err(TaskError::Invalid(_))
        ));
        assert!(valid_task_id(&next_task_id(&ids)));
    }

    #[test]
    fn a_new_record_is_a_draft_at_version_one() {
        let task = task_record("project", "a234", &new(), 42);
        assert_eq!(task.id, "a234");
        assert_eq!(task.project, "project");
        assert_eq!(task.status, Status::Draft);
        assert_eq!(task.stage, None);
        assert_eq!((task.created, task.updated, task.version), (42, 42, 1));
        assert_eq!(task.body, "# Store tasks\n");
        assert!(task.goal.is_empty());
        assert!(task.plan.is_empty());
        assert!(task.acceptance.is_empty());
        assert!(task.review.is_empty());
        assert!(task.summary.is_empty());
        assert_eq!(task.kind, Kind::Feature);
    }

    #[test]
    fn task_slug_validation_applies_to_create_and_set() {
        let long = "a".repeat(41);
        for slug in ["", "abcd", "Uppercase", "-leading", "trailing-", &long] {
            assert!(matches!(
                check_new_task(
                    "orch",
                    &NewTask {
                        slug: slug.into(),
                        ..new()
                    }
                ),
                Err(TaskError::Invalid(_))
            ));
            assert!(matches!(
                check_set(
                    "orch",
                    &SetRequest {
                        intent: None,
                        version: 1,
                        patch: TaskPatch {
                            slug: Some(slug.into()),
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
                ),
                Err(TaskError::Invalid(_))
            ));
        }
    }

    #[test]
    fn write_validation_checks_patch_names_text_stage_and_comments() {
        let empty = TaskPatch {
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
        };
        assert!(patch_fields(&empty).is_empty());
        assert!(matches!(
            check_set(
                "orch",
                &SetRequest {
                    intent: None,
                    version: 1,
                    patch: empty.clone()
                }
            ),
            Err(TaskError::Invalid(_))
        ));
        let patch = TaskPatch {
            title: Some("Renamed".into()),
            grade: Some("é".repeat(MAX_GRADE)),
            labels: Some(vec!["api".into()]),
            assignee: Some("worker-1".into()),
            body: Some("é".repeat(MAX_BODY)),
            ..empty.clone()
        };
        assert_eq!(
            patch_fields(&patch),
            ["title", "grade", "labels", "assignee", "body"]
        );
        check_set(
            "orch",
            &SetRequest {
                version: 1,
                patch,
                intent: None,
            },
        )
        .unwrap();
        for patch in [
            TaskPatch {
                title: Some(String::new()),
                ..empty.clone()
            },
            TaskPatch {
                title: Some("x".repeat(MAX_TITLE + 1)),
                ..empty.clone()
            },
            TaskPatch {
                labels: Some(vec!["Bad Label".into()]),
                ..empty.clone()
            },
            TaskPatch {
                assignee: Some("Worker".into()),
                ..empty.clone()
            },
            TaskPatch {
                parent: Some("a238".into()),
                ..empty.clone()
            },
            TaskPatch {
                grade: Some("x".repeat(MAX_GRADE + 1)),
                ..empty.clone()
            },
            TaskPatch {
                body: Some("x".repeat(MAX_BODY + 1)),
                ..empty.clone()
            },
        ] {
            assert!(matches!(
                check_set(
                    "orch",
                    &SetRequest {
                        version: 1,
                        patch,
                        intent: None,
                    },
                ),
                Err(TaskError::Invalid(_))
            ));
        }

        check_move(
            "orch",
            &MoveRequest {
                version: 1,
                status: Status::InProgress,
                stage: Some(Stage::Implement),
                reason: None,
                max_attempts: None,
                baseline: None,
                max_in_progress: None,
                overlap_reason: None,
            },
        )
        .unwrap();
        assert!(matches!(
            check_move(
                "orch",
                &MoveRequest {
                    version: 1,
                    status: Status::Ready,
                    stage: Some(Stage::Implement),
                    reason: None,
                    max_attempts: None,
                    baseline: None,
                    max_in_progress: None,
                    overlap_reason: None,
                },
            ),
            Err(TaskError::Invalid(_))
        ));
        check_comment(
            "orch",
            &CommentRequest {
                kind: specdev_api::task::EventKind::Report,
                body: "é".repeat(MAX_COMMENT),
            },
        )
        .unwrap();
        for request in [
            CommentRequest {
                kind: specdev_api::task::EventKind::Created,
                body: "x".into(),
            },
            CommentRequest {
                kind: specdev_api::task::EventKind::Comment,
                body: String::new(),
            },
            CommentRequest {
                kind: specdev_api::task::EventKind::Comment,
                body: "x".repeat(MAX_COMMENT + 1),
            },
        ] {
            assert!(matches!(
                check_comment("orch", &request),
                Err(TaskError::Invalid(_))
            ));
        }
        assert_eq!(
            position(Status::InProgress, Some(Stage::Review)),
            "in-progress/review"
        );
        assert_eq!(position(Status::Done, None), "done");
        assert!(matches!(
            check_link_request(&LinkRequest {
                version: 1,
                to: "a238".into(),
                kind: specdev_api::task::LinkKind::Relates,
                remove: false,
            }),
            Err(TaskError::NotFound(_))
        ));
    }

    #[test]
    fn projections_use_api_field_names_and_reject_unknown_ones() {
        let task = task_record("project", "a234", &new(), 42);
        let full = task_map(task).unwrap();
        assert_eq!(full["id"], "a234");
        assert!(full.get("short").is_none());
        let fields = vec!["id".to_string(), "title".to_string()];
        check_fields(&fields).unwrap();
        let selected = project_task(full.clone(), Some(&fields));
        assert_eq!(selected.len(), 2);
        assert_eq!(selected["id"], "a234");
        assert_eq!(selected["title"], "Store tasks");
        assert_eq!(project_task(full.clone(), Some(&[])), Map::new());
        assert_eq!(project_task(full, None).len(), 24);
        assert!(matches!(
            check_fields(&["short".into()]),
            Err(TaskError::Invalid(_))
        ));
    }
}

//! Stored tasks: their records, history, and links. [`TaskRepo`] is the
//! closed set of task operations; routes reach the store only through it,
//! and every write is one transaction. [`surreal`] is the only
//! implementation and the only place that writes SurrealQL for tasks.
//!
//! Task ids are short and project-scoped. Validation happens here, before
//! an id reaches a statement or a value reaches the store.

// The HTTP routes wire this repository into the server.

mod surreal;

use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use specdev_api::task::{
    CommentRequest, Link, LinkRequest, ListQuery, MAX_COMMENT, MAX_TEXT, MAX_TITLE,
    MoveRequest, NewTask, SetRequest, Stage, Status, Task, TaskEvent, TaskPatch,
    valid_task_id,
};
use specdev_api::v1;

// Re-exported for the HTTP repository wiring.
pub use surreal::SurrealTasks;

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
}

/// Field names accepted by a projected [`TaskRepo::get`].
pub(crate) const TASK_FIELDS: &[&str] = &[
    "id",
    "project",
    "title",
    "kind",
    "status",
    "stage",
    "priority",
    "risk",
    "labels",
    "assignee",
    "parent",
    "source",
    "scope",
    "goal",
    "plan",
    "acceptance",
    "review",
    "summary",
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
    if v1::valid_agent(name) {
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
    check_labels(&new.labels)?;
    if let Some(parent) = &new.parent {
        check_parent_id(parent)?;
    }
    check_text(&new.goal, "the goal", MAX_TEXT)?;
    check_text(&new.plan, "the plan", MAX_TEXT)?;
    check_text(&new.acceptance, "the acceptance criteria", MAX_TEXT)
}

/// Names of the fields a patch changes, in API field order.
pub(crate) fn patch_fields(patch: &TaskPatch) -> Vec<String> {
    let mut fields = Vec::new();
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
    if patch.goal.is_some() {
        fields.push("goal".into());
    }
    if patch.plan.is_some() {
        fields.push("plan".into());
    }
    if patch.acceptance.is_some() {
        fields.push("acceptance".into());
    }
    if patch.review.is_some() {
        fields.push("review".into());
    }
    if patch.summary.is_some() {
        fields.push("summary".into());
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
    if let Some(goal) = &patch.goal {
        check_text(goal, "the goal", MAX_TEXT)?;
    }
    if let Some(plan) = &patch.plan {
        check_text(plan, "the plan", MAX_TEXT)?;
    }
    if let Some(acceptance) = &patch.acceptance {
        check_text(acceptance, "the acceptance criteria", MAX_TEXT)?;
    }
    if let Some(review) = &patch.review {
        check_text(review, "the review", MAX_TEXT)?;
    }
    if let Some(summary) = &patch.summary {
        check_text(summary, "the summary", MAX_TEXT)?;
    }
    Ok(())
}

/// Validate a status move. Moving out of in-progress clears the stage.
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

/// Validate a link request before either task is loaded.
pub(crate) fn check_link_request(
    id: &str,
    request: &LinkRequest,
) -> Result<(), TaskError> {
    check_task_id(&request.to)?;
    if request.to == id {
        return Err(TaskError::Invalid("a task cannot link to itself".into()));
    }
    Ok(())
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
        title: new.title.clone(),
        kind: new.kind,
        status: Status::Draft,
        stage: None,
        priority: new.priority,
        risk: new.risk,
        labels: new.labels.clone(),
        assignee: None,
        parent: new.parent.clone(),
        source: new.source.clone(),
        scope: new.scope.clone(),
        goal: new.goal.clone(),
        plan: new.plan.clone(),
        acceptance: new.acceptance.clone(),
        review: String::new(),
        summary: String::new(),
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
    use specdev_api::task::Kind;

    fn new() -> NewTask {
        NewTask {
            title: "Store tasks".into(),
            kind: Kind::Feature,
            priority: specdev_api::task::Priority::P1,
            risk: specdev_api::task::Risk::Safe,
            labels: vec!["api".into()],
            parent: Some("a234".into()),
            source: Some("specs/tracks/task-store.md".into()),
            scope: vec!["crates/server".into()],
            goal: "One repository.".into(),
            plan: "Copy the mailbox patterns.".into(),
            acceptance: "The scenarios pass.".into(),
        }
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
                goal: "é".repeat(MAX_TEXT),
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
                goal: "é".repeat(MAX_TEXT + 1),
                ..new()
            },
            NewTask {
                plan: "x".repeat(MAX_TEXT + 1),
                ..new()
            },
            NewTask {
                acceptance: "x".repeat(MAX_TEXT + 1),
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
        assert!(task.review.is_empty());
        assert!(task.summary.is_empty());
        assert_eq!(task.kind, Kind::Feature);
    }

    #[test]
    fn write_validation_checks_patch_names_text_stage_and_comments() {
        let empty = TaskPatch {
            title: None,
            kind: None,
            priority: None,
            risk: None,
            labels: None,
            assignee: None,
            parent: None,
            source: None,
            scope: None,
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
                    version: 1,
                    patch: empty.clone()
                }
            ),
            Err(TaskError::Invalid(_))
        ));
        let patch = TaskPatch {
            title: Some("Renamed".into()),
            labels: Some(vec!["api".into()]),
            assignee: Some("worker-1".into()),
            goal: Some("é".repeat(MAX_TEXT)),
            ..empty.clone()
        };
        assert_eq!(
            patch_fields(&patch),
            ["title", "labels", "assignee", "goal"]
        );
        check_set("orch", &SetRequest { version: 1, patch }).unwrap();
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
                review: Some("x".repeat(MAX_TEXT + 1)),
                ..empty.clone()
            },
            TaskPatch {
                summary: Some("x".repeat(MAX_TEXT + 1)),
                ..empty.clone()
            },
        ] {
            assert!(matches!(
                check_set("orch", &SetRequest { version: 1, patch }),
                Err(TaskError::Invalid(_))
            ));
        }

        check_move(
            "orch",
            &MoveRequest {
                version: 1,
                status: Status::InProgress,
                stage: Some(Stage::Implement),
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
            check_link_request(
                "a234",
                &LinkRequest {
                    version: 1,
                    to: "a234".into(),
                    kind: specdev_api::task::LinkKind::Relates,
                    remove: false,
                },
            ),
            Err(TaskError::Invalid(_))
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
        assert_eq!(project_task(full, None).len(), 18);
        assert!(matches!(
            check_fields(&["short".into()]),
            Err(TaskError::Invalid(_))
        ));
    }
}

//! Tasks stored by the server: their records, history, links, the files they
//! plan to change, and the request and response bodies shared by the CLI and
//! server. This module defines only the wire contract; validation and
//! storage live elsewhere.
//!
//! Task ids are four lowercase base32 characters. Text limits count
//! characters, not bytes, and timestamps are milliseconds since the Unix
//! epoch.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Longest task title, in characters.
pub const MAX_TITLE: usize = 200;
/// Longest task text field, in characters.
pub const MAX_TEXT: usize = 20_000;
/// Longest task body, in characters (64 KiB).
pub const MAX_BODY: usize = 64 * 1024;
/// Longest task comment, in characters.
pub const MAX_COMMENT: usize = 4_000;
/// Most files one task may name; see [`FilesRequest`] and [`valid_files`].
pub const MAX_FILES: usize = 10_000;
/// Longest project-relative file path in the task → files graph, in
/// characters; see [`valid_file_path`].
pub const MAX_FILE_PATH: usize = 1_024;

/// Whether `id` has the shape of a task id: four lowercase base32
/// characters, `a-z2-7`.
pub fn valid_task_id(id: &str) -> bool {
    id.len() == 4
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte))
}

/// Whether `slug` is 5–40 lowercase ASCII letters, digits, or single hyphens
/// between non-empty segments. The minimum keeps slugs distinct from short ids.
pub fn valid_task_slug(slug: &str) -> bool {
    (5..=40).contains(&slug.len())
        && slug.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

/// Whether `path` can name a file in the task → files graph: a
/// project-relative path in canonical spelling, so that two tasks naming one
/// file always name it the same way and no overlap is missed over spelling.
/// At most [`MAX_FILE_PATH`] characters, and `/`-separated segments that are
/// none of them empty, `.`, or `..`. So `src/lib.rs` qualifies, while
/// `/src/lib.rs`, `src/../lib.rs`, `./lib.rs`, `src//lib.rs`, and `src/` do
/// not.
pub fn valid_file_path(path: &str) -> bool {
    path.chars().count() <= MAX_FILE_PATH
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// Whether `files` can replace a task's files ([`FilesRequest::files`]): at
/// most [`MAX_FILES`] paths, each one a valid file path
/// ([`valid_file_path`]), and no two the same. Their order is free.
pub fn valid_files(files: &[String]) -> bool {
    files.len() <= MAX_FILES
        && files.iter().all(|path| valid_file_path(path))
        && files.iter().collect::<HashSet<_>>().len() == files.len()
}

/// An enum was given a value outside its wire vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {field} '{value}'; expected one of: {allowed}")]
pub struct ParseError {
    field: &'static str,
    value: String,
    allowed: String,
}

impl ParseError {
    pub(crate) fn new(field: &'static str, value: String, allowed: String) -> Self {
        Self {
            field,
            value,
            allowed,
        }
    }
}

macro_rules! enum_text {
    ($enum:ident, $field:literal, { $($variant:ident => $value:literal),+ $(,)? }) => {
        impl $enum {
            /// Every accepted wire value, in display order.
            pub const VALUES: &'static [&'static str] = &[$($value),+];

            /// The value used in JSON and on the command line.
            pub fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$variant => $value),+
                }
            }
        }

        impl fmt::Display for $enum {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $enum {
            type Err = ParseError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                match value {
                    $($value => Ok(Self::$variant),)+
                    _ => Err(ParseError {
                        field: $field,
                        value: value.to_owned(),
                        allowed: Self::VALUES.join(", "),
                    }),
                }
            }
        }
    };
}

/// What kind of work a task contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Bug,
    Feature,
    Chore,
    Research,
    Maintenance,
}

enum_text!(Kind, "task kind", {
    Bug => "bug",
    Feature => "feature",
    Chore => "chore",
    Research => "research",
    Maintenance => "maintenance",
});

/// Where a task is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Draft,
    Ready,
    InProgress,
    Approval,
    Done,
    Blocked,
    Dropped,
}

enum_text!(Status, "task status", {
    Draft => "draft",
    Ready => "ready",
    InProgress => "in-progress",
    Approval => "approval",
    Done => "done",
    Blocked => "blocked",
    Dropped => "dropped",
});

/// The active stage of work on a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    Implement,
    Verify,
    Review,
    Fix,
}

enum_text!(Stage, "task stage", {
    Implement => "implement",
    Verify => "verify",
    Review => "review",
    Fix => "fix",
});

/// Scheduling priority; ordinary tasks default to [`P2`](Self::P2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Priority {
    P0,
    P1,
    #[default]
    P2,
    P3,
}

enum_text!(Priority, "task priority", {
    P0 => "p0",
    P1 => "p1",
    P2 => "p2",
    P3 => "p3",
});

/// How much care a task's changes require; the default is
/// [`Safe`](Self::Safe).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Risk {
    #[default]
    Safe,
    NeedsApproval,
    Destructive,
}

enum_text!(Risk, "task risk", {
    Safe => "safe",
    NeedsApproval => "needs-approval",
    Destructive => "destructive",
});

/// How one task depends on another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LinkKind {
    Blocks,
    Depends,
    Relates,
    Duplicates,
}

enum_text!(LinkKind, "task link kind", {
    Blocks => "blocks",
    Depends => "depends",
    Relates => "relates",
    Duplicates => "duplicates",
});

/// What a task history entry records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EventKind {
    Created,
    Set,
    Transition,
    DraftApproved,
    Scope,
    Blocked,
    Dropped,
    Accepted,
    Comment,
    Report,
    Review,
    /// Legacy: an approval quote from before approvals became a state. No
    /// longer written; kept so old timelines still read.
    Approval,
    Remark,
    /// The actor claimed a task that had no owner by starting it.
    Owner,
    /// The task was started although its files overlap an in-progress task's;
    /// the data is an [`OverlapEventData`].
    Overlap,
}

enum_text!(EventKind, "task event kind", {
    Created => "created",
    Set => "set",
    Transition => "transition",
    DraftApproved => "draft-approved",
    Scope => "scope",
    Blocked => "blocked",
    Dropped => "dropped",
    Accepted => "accepted",
    Comment => "comment",
    Report => "report",
    Review => "review",
    Approval => "approval",
    Remark => "remark",
    Owner => "owner",
    Overlap => "overlap",
});

impl EventKind {
    /// Whether this is a human-readable event accepted by the comment
    /// route rather than a system-generated history event.
    pub fn is_comment(&self) -> bool {
        matches!(
            self,
            Self::Comment | Self::Report | Self::Review | Self::Remark
        )
    }
}

/// A task as stored by the server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    /// Four lowercase base32 characters; see [`valid_task_id`].
    pub id: String,
    /// The trusted project's id.
    pub project: String,
    /// Project-scoped readable identifier; see [`valid_task_slug`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// At most [`MAX_TITLE`] characters.
    pub title: String,
    pub kind: Kind,
    pub status: Status,
    /// The active stage, when the task has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    pub priority: Priority,
    pub risk: Risk,
    /// The grade assigned to the task's implementation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<String>,
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// The parent task's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Where the task came from, such as a spec path or issue reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Project-relative paths the task may change.
    pub scope: Vec<String>,
    /// One Markdown document; at most [`MAX_BODY`] characters.
    #[serde(default)]
    pub body: String,
    /// At most [`MAX_TEXT`] characters. Replaced by body; removed in unit 9.
    pub goal: String,
    /// At most [`MAX_TEXT`] characters. Replaced by body; removed in unit 9.
    pub plan: String,
    /// At most [`MAX_TEXT`] characters. Replaced by body; removed in unit 9.
    pub acceptance: String,
    /// At most [`MAX_TEXT`] characters. Replaced by body; removed in unit 9.
    pub review: String,
    /// Closing summary; absent when empty. Replaced by body; removed in unit 9.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// Number of implementation attempts.
    #[serde(default)]
    pub attempts: u32,
    /// Why the task is blocked; absent unless it is blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    /// Whether the human approved the draft.
    #[serde(default)]
    pub approved: bool,
    /// Project-relative paths in the approved implementation scope.
    #[serde(default)]
    pub approved_scope: Vec<String>,
    /// Project-relative paths already changed when work started.
    #[serde(default)]
    pub baseline: Vec<String>,
    /// Milliseconds since the Unix epoch.
    pub created: i64,
    /// Milliseconds since the Unix epoch.
    pub updated: i64,
    /// Incremented on every mutation; mutations name the version they saw.
    pub version: u64,
}

/// One entry in a task's append-only history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskEvent {
    pub id: String,
    /// The task's id.
    pub task: String,
    /// Milliseconds since the Unix epoch.
    pub at: i64,
    pub actor: String,
    pub kind: EventKind,
    /// At most [`MAX_COMMENT`] characters; empty for system events.
    #[serde(default)]
    pub body: String,
    /// Event-specific structured details; absent when null.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
}

/// A directed relationship between two tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// The source task's id.
    pub from: String,
    /// The related task's id.
    pub to: String,
    pub kind: LinkKind,
}

/// `POST /tasks`: create a task. The server assigns its id, project,
/// initial status, timestamps, and version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewTask {
    /// At most [`MAX_TITLE`] characters.
    pub title: String,
    /// Project-scoped readable identifier; see [`valid_task_slug`].
    #[serde(skip_serializing_if = "String::is_empty")]
    pub slug: String,
    pub kind: Kind,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub risk: Risk,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default)]
    pub scope: Vec<String>,
    /// One Markdown document; at most [`MAX_BODY`] characters.
    #[serde(default)]
    pub body: String,
    /// At most [`MAX_TEXT`] characters.
    #[serde(default)]
    pub goal: String,
    /// At most [`MAX_TEXT`] characters.
    #[serde(default)]
    pub plan: String,
    /// At most [`MAX_TEXT`] characters.
    #[serde(default)]
    pub acceptance: String,
}

/// `GET /tasks`: filters are combined with AND. Omitted filters match
/// every task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// Only tasks updated at or after this many milliseconds since the
    /// Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_since: Option<i64>,
}

/// Fields editable through [`SetRequest`]. An absent field leaves the
/// stored value unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<Risk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// `POST /tasks/{id}/set`: apply a patch if `version` is current.
///
/// The server records a `set` event with [`SetEventData`], including the
/// patched fields, optional body intent, and old and new non-body values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetRequest {
    pub version: u64,
    pub patch: TaskPatch,
    /// Describes the operation behind a body write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<SetIntent>,
}

/// A body write operation recorded in the `intent` of a [`SetEventData`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SetIntent {
    /// Change a checkbox's state.
    Tick {
        /// Section heading text.
        section: String,
        /// One-based item number within the section.
        index: usize,
        /// First line of the item text, as written.
        text: String,
        /// New checkbox state.
        checked: bool,
    },
    /// Add, reword, or delete a remark.
    Remark {
        action: RemarkAction,
        /// Section heading text.
        section: String,
        /// One-based item number within the section, or `None` for a block.
        index: Option<usize>,
    },
    /// Edit the body, with line counts for each changed section.
    Edit { sections: Vec<SectionChange> },
}

/// The operation performed on a remark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RemarkAction {
    Add,
    Reword,
    Delete,
}

/// Added and removed line counts for one section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionChange {
    /// Heading text, or an empty string for text before the first heading.
    pub name: String,
    pub added: usize,
    pub removed: usize,
}

/// Data recorded for a `set` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetEventData {
    /// Names of the patched fields.
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<SetIntent>,
    /// Old and new values keyed by non-body field name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub changes: BTreeMap<String, FieldChange>,
}

/// The old and new JSON values of a non-body field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldChange {
    pub from: Value,
    pub to: Value,
}

/// Data recorded for an `overlap` event: the task was started although its
/// files overlap an in-progress task's. The event goes on the started task
/// and on each task it overlaps; on those, `with` names the task that
/// started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlapEventData {
    /// Why the start went ahead anyway; at most [`MAX_COMMENT`] characters.
    pub reason: String,
    /// The short ids of the other tasks sharing the files, sorted.
    pub with: Vec<String>,
    /// The files shared with those tasks, sorted.
    pub paths: Vec<String>,
}

/// `POST /tasks/{id}/delete`: delete a done or dropped task if the version
/// is current.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeleteRequest {
    pub version: u64,
}

/// The deleted task's id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeleteReply {
    pub id: String,
}

/// `POST /tasks/{id}/approve`: mark the draft approved if `version` is
/// current.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApproveRequest {
    pub version: u64,
}

/// `POST /tasks/{id}/scope`: add and remove project-relative paths if
/// `version` is current, recording why the approved implementation changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScopeRequest {
    pub version: u64,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
    pub reason: String,
}

/// `POST /tasks/{id}/move`: change status and optionally the active
/// stage if `version` is current.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveRequest {
    pub version: u64,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// Why the task is being blocked or dropped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Repair-attempt cap for a verify-to-fix move. Exceeding it blocks the task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u32>,
    /// Project-relative paths already changed when ready work starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Vec<String>>,
    /// How many tasks of the project may be in progress at once: the
    /// caller's `[pipeline] max_in_progress`, where 0 = unlimited. Read only
    /// by a start (ready → in-progress). Absent also means unlimited, so a
    /// CLI that predates the setting is never refused for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_in_progress: Option<u32>,
    /// Why this start may go ahead although the task's files overlap an
    /// in-progress task's; at most [`MAX_COMMENT`] characters. Absent, such
    /// an overlap refuses the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap_reason: Option<String>,
}

/// `POST /tasks/{id}/comment`: append a human-readable event. Only
/// kinds for which [`EventKind::is_comment`] is true are accepted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommentRequest {
    pub kind: EventKind,
    /// At most [`MAX_COMMENT`] characters.
    pub body: String,
}

/// `POST /tasks/{id}/link`: add or remove a link if `version` is
/// current.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkRequest {
    pub version: u64,
    pub to: String,
    pub kind: LinkKind,
    /// Remove the relationship instead of adding it.
    #[serde(default)]
    pub remove: bool,
}

/// `POST /tasks/{id}/files`: replace the files the task plans to change
/// with `files`, the whole set at once; see [`valid_files`]. The CLI derives
/// them from the task's scope and syncs them before anything reads the
/// graph, so the request carries no version: a later sync replaces an
/// earlier one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilesRequest {
    /// Project-relative paths in canonical spelling ([`valid_file_path`]); at
    /// most [`MAX_FILES`], no two the same. An empty list clears the task's
    /// files.
    pub files: Vec<String>,
}

/// Two tasks of one project that plan to change the same file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conflict {
    /// The lower of the two short ids.
    pub a: String,
    /// The higher of the two short ids.
    pub b: String,
    /// The files both tasks name, sorted.
    pub paths: Vec<String>,
}

/// `GET /tasks`: the matching tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskList {
    pub tasks: Vec<Task>,
}

/// `GET /tasks/{id}/events`: the task's history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskEvents {
    pub events: Vec<TaskEvent>,
}

/// `GET /tasks/{id}`: the task and its directed links.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskView {
    pub task: Task,
    pub links: Vec<Link>,
}

/// `GET /tasks/{id}/files`, and the reply of `POST` on the same route: the
/// task and the files it plans to change, as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilesReply {
    /// The task's short id, whichever of id or slug the request named.
    pub task: String,
    /// The stored set: distinct and sorted.
    pub files: Vec<String>,
}

/// `GET /tasks/conflicts`: the overlaps of the caller's project. A pair is
/// listed when both tasks are open (not done or dropped) and they name a
/// common file, so a plan can see clashes before either task starts. With `?task=<id>`, only the pairs that include that task. Ordered by
/// `a`, then `b`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConflictsReply {
    pub conflicts: Vec<Conflict>,
}

#[cfg(test)]
mod tests {
    use std::fmt::Debug;

    use serde::de::DeserializeOwned;

    use super::*;

    fn task() -> Task {
        Task {
            id: "k7f3".into(),
            project: "0123456789abcdef".into(),
            slug: Some("shared-task".into()),
            title: "Shared task types".into(),
            kind: Kind::Feature,
            status: Status::InProgress,
            stage: Some(Stage::Implement),
            priority: Priority::P1,
            risk: Risk::NeedsApproval,
            grade: Some("M".into()),
            labels: vec!["api".into(), "task-store".into()],
            assignee: Some("worker-1".into()),
            parent: Some("a2b3".into()),
            source: Some("specs/tracks/task-store.md".into()),
            scope: vec!["crates/api".into()],
            body: "# Shared task types\n".into(),
            goal: "One wire format".into(),
            plan: "Add the types and tests.".into(),
            acceptance: "Both crates compile.".into(),
            review: "Pending.".into(),
            summary: "Done.".into(),
            attempts: 1,
            blocked_reason: None,
            approved: true,
            approved_scope: vec!["crates/api".into()],
            baseline: vec!["Cargo.lock".into()],
            created: 1_700_000_000_000,
            updated: 1_700_000_000_001,
            version: 3,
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

    fn round_trip<T>(value: &T)
    where
        T: Debug + PartialEq + Serialize + DeserializeOwned,
    {
        let json = serde_json::to_value(value).unwrap();
        assert_eq!(serde_json::from_value::<T>(json).unwrap(), *value);
    }

    fn check_enum<T>(values: &[(&str, T)])
    where
        T: Debug + PartialEq + FromStr + fmt::Display,
        T::Err: Debug + fmt::Display,
    {
        for (text, expected) in values {
            let parsed: T = text.parse().unwrap();
            assert_eq!(&parsed, expected);
            assert_eq!(parsed.to_string(), *text);
        }

        let error = "unknown".parse::<T>().unwrap_err().to_string();
        for (text, _) in values {
            assert!(error.contains(text), "{error}");
        }
    }

    #[test]
    fn task_slugs_are_distinct_from_short_ids_and_use_single_hyphens() {
        for slug in ["abcde", "a-b-c", "sync-pi-store", &"a".repeat(40)] {
            assert!(valid_task_slug(slug), "{slug}");
        }
        for slug in [
            "",
            "abcd",
            "Abcde",
            "-abcde",
            "abcde-",
            "abc--def",
            "abc_def",
            "abcde/",
            "éabcd",
            &"a".repeat(41),
        ] {
            assert!(!valid_task_slug(slug), "{slug}");
        }
    }

    #[test]
    fn task_round_trips_and_omits_an_empty_summary() {
        round_trip(&task());

        let mut bare = task();
        bare.summary.clear();
        bare.stage = None;
        bare.assignee = None;
        bare.parent = None;
        bare.source = None;
        bare.grade = None;
        bare.blocked_reason = None;
        bare.slug = None;
        let json = serde_json::to_value(&bare).unwrap();
        for field in [
            "summary",
            "slug",
            "stage",
            "assignee",
            "parent",
            "source",
            "grade",
            "blocked_reason",
        ] {
            assert!(json.get(field).is_none(), "{json}");
        }
        round_trip(&bare);
    }

    #[test]
    fn old_task_json_defaults_the_pipeline_fields() {
        let mut json = serde_json::to_value(task()).unwrap();
        for field in [
            "body",
            "slug",
            "grade",
            "attempts",
            "blocked_reason",
            "approved",
            "approved_scope",
            "baseline",
        ] {
            json.as_object_mut().unwrap().remove(field);
        }
        // A row from before approvals became a state still reads; the old
        // quote is ignored and the draft counts as unapproved.
        json["approval"] = serde_json::json!("Go ahead.");
        let old: Task = serde_json::from_value(json).unwrap();
        assert!(old.body.is_empty());
        assert!(old.slug.is_none());
        assert!(old.grade.is_none());
        assert_eq!(old.attempts, 0);
        assert!(old.blocked_reason.is_none());
        assert!(!old.approved);
        assert!(old.approved_scope.is_empty());
        assert!(old.baseline.is_empty());
    }

    #[test]
    fn every_request_round_trips() {
        round_trip(&NewTask {
            title: "A task".into(),
            slug: "a-task".into(),
            kind: Kind::Bug,
            priority: Priority::P0,
            risk: Risk::Destructive,
            labels: vec!["urgent".into()],
            parent: Some("k7f3".into()),
            source: Some("issue-42".into()),
            scope: vec!["src".into()],
            body: "# Fix it\n".into(),
            goal: "Fix it.".into(),
            plan: "Reproduce first.".into(),
            acceptance: "The test passes.".into(),
        });
        round_trip(&ListQuery {
            status: Some(Status::Ready),
            kind: Some(Kind::Chore),
            priority: Some(Priority::P3),
            label: Some("api".into()),
            assignee: Some("worker-1".into()),
            updated_since: Some(1_700_000_000_000),
        });
        round_trip(&TaskPatch {
            slug: Some("renamed-task".into()),
            title: Some("Renamed".into()),
            kind: Some(Kind::Maintenance),
            priority: Some(Priority::P2),
            risk: Some(Risk::Safe),
            grade: Some("L".into()),
            labels: Some(vec!["new".into()]),
            assignee: Some("worker-2".into()),
            parent: Some("a2b3".into()),
            source: Some("spec".into()),
            scope: Some(vec!["crates/api".into()]),
            body: Some("# New body\n".into()),
            goal: Some("New goal".into()),
            plan: Some("New plan".into()),
            acceptance: Some("New acceptance".into()),
            review: Some("Reviewed".into()),
            summary: Some("Closed".into()),
        });
        round_trip(&SetRequest {
            version: 3,
            intent: None,
            patch: TaskPatch {
                title: Some("Renamed".into()),
                ..empty_patch()
            },
        });
        round_trip(&ApproveRequest { version: 3 });
        round_trip(&DeleteRequest { version: 3 });
        round_trip(&DeleteReply { id: "abcd".into() });
        round_trip(&ScopeRequest {
            version: 3,
            add: vec!["crates/api".into()],
            remove: vec!["src".into()],
            reason: "The shared contract moved.".into(),
        });
        round_trip(&MoveRequest {
            version: 3,
            status: Status::Done,
            stage: None,
            reason: None,
            max_attempts: Some(2),
            baseline: Some(vec!["Cargo.lock".into()]),
            max_in_progress: Some(2),
            overlap_reason: Some("The edits do not meet.".into()),
        });
        round_trip(&CommentRequest {
            kind: EventKind::Report,
            body: "Ready for review.".into(),
        });
        round_trip(&LinkRequest {
            version: 3,
            to: "a2b3".into(),
            kind: LinkKind::Blocks,
            remove: false,
        });
    }

    #[test]
    fn set_intent_wire_shapes_round_trip() {
        use serde_json::json;

        let cases = [
            (
                SetIntent::Tick {
                    section: "Acceptance".into(),
                    index: 2,
                    text: "Build passes".into(),
                    checked: true,
                },
                json!({
                    "kind": "tick", "section": "Acceptance", "index": 2,
                    "text": "Build passes", "checked": true
                }),
            ),
            (
                SetIntent::Remark {
                    action: RemarkAction::Reword,
                    section: "Plan".into(),
                    index: Some(3),
                },
                json!({"kind": "remark", "action": "reword", "section": "Plan", "index": 3}),
            ),
            (
                SetIntent::Edit {
                    sections: vec![SectionChange {
                        name: "Plan".into(),
                        added: 6,
                        removed: 2,
                    }],
                },
                json!({"kind": "edit", "sections": [{"name": "Plan", "added": 6, "removed": 2}]}),
            ),
        ];
        for (intent, wire) in cases {
            assert_eq!(serde_json::to_value(&intent).unwrap(), wire);
            assert_eq!(serde_json::from_value::<SetIntent>(wire).unwrap(), intent);
        }
    }

    #[test]
    fn legacy_set_request_omits_intent() {
        let wire = serde_json::json!({"version": 3, "patch": {"title": "Renamed"}});
        let request: SetRequest = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(request.intent, None);
        assert_eq!(serde_json::to_value(request).unwrap(), wire);
    }

    #[test]
    fn set_event_data_round_trips_with_and_without_changes() {
        use serde_json::json;

        let bare = json!({"fields": ["body"]});
        let body = json!({
            "fields": ["body"],
            "intent": {"kind": "remark", "action": "add", "section": "Plan", "index": null}
        });
        let changed = json!({
            "fields": ["priority"],
            "changes": {"priority": {"from": "p2", "to": "p1"}}
        });
        for wire in [bare, body, changed] {
            let data: SetEventData = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(serde_json::to_value(data).unwrap(), wire);
        }
    }

    #[test]
    fn events_links_and_responses_round_trip() {
        let event = TaskEvent {
            id: "event-1".into(),
            task: "k7f3".into(),
            at: 1_700_000_000_002,
            actor: "worker-1".into(),
            kind: EventKind::Transition,
            body: String::new(),
            data: serde_json::json!({"from": "ready", "to": "in-progress"}),
        };
        let link = Link {
            from: "k7f3".into(),
            to: "a2b3".into(),
            kind: LinkKind::Relates,
        };
        round_trip(&event);
        round_trip(&link);
        round_trip(&TaskList {
            tasks: vec![task()],
        });
        round_trip(&TaskEvents {
            events: vec![event.clone()],
        });
        round_trip(&TaskView {
            task: task(),
            links: vec![link],
        });
    }

    #[test]
    fn enums_parse_and_display_round_trip() {
        check_enum(&[
            ("bug", Kind::Bug),
            ("feature", Kind::Feature),
            ("chore", Kind::Chore),
            ("research", Kind::Research),
            ("maintenance", Kind::Maintenance),
        ]);
        check_enum(&[
            ("draft", Status::Draft),
            ("ready", Status::Ready),
            ("in-progress", Status::InProgress),
            ("approval", Status::Approval),
            ("done", Status::Done),
            ("blocked", Status::Blocked),
            ("dropped", Status::Dropped),
        ]);
        check_enum(&[
            ("implement", Stage::Implement),
            ("verify", Stage::Verify),
            ("review", Stage::Review),
            ("fix", Stage::Fix),
        ]);
        check_enum(&[
            ("p0", Priority::P0),
            ("p1", Priority::P1),
            ("p2", Priority::P2),
            ("p3", Priority::P3),
        ]);
        check_enum(&[
            ("safe", Risk::Safe),
            ("needs-approval", Risk::NeedsApproval),
            ("destructive", Risk::Destructive),
        ]);
        check_enum(&[
            ("blocks", LinkKind::Blocks),
            ("depends", LinkKind::Depends),
            ("relates", LinkKind::Relates),
            ("duplicates", LinkKind::Duplicates),
        ]);
        check_enum(&[
            ("created", EventKind::Created),
            ("set", EventKind::Set),
            ("transition", EventKind::Transition),
            ("draft-approved", EventKind::DraftApproved),
            ("scope", EventKind::Scope),
            ("blocked", EventKind::Blocked),
            ("dropped", EventKind::Dropped),
            ("accepted", EventKind::Accepted),
            ("comment", EventKind::Comment),
            ("report", EventKind::Report),
            ("review", EventKind::Review),
            ("approval", EventKind::Approval),
            ("remark", EventKind::Remark),
            ("owner", EventKind::Owner),
            ("overlap", EventKind::Overlap),
        ]);
    }

    #[test]
    fn enum_wire_names_are_kebab_case() {
        assert_eq!(
            serde_json::to_value(Status::InProgress).unwrap(),
            "in-progress"
        );
        assert_eq!(
            serde_json::to_value(Risk::NeedsApproval).unwrap(),
            "needs-approval"
        );
        assert_eq!(
            serde_json::from_value::<Status>(serde_json::json!("in-progress"))
                .unwrap(),
            Status::InProgress
        );
        assert_eq!(
            serde_json::from_value::<Risk>(serde_json::json!("needs-approval"))
                .unwrap(),
            Risk::NeedsApproval
        );
    }

    #[test]
    fn optional_request_fields_have_defaults() {
        let new: NewTask = serde_json::from_str(
            r#"{"title":"A task","slug":"a-task","kind":"bug"}"#,
        )
        .unwrap();
        assert_eq!(new.slug, "a-task");
        assert_eq!(new.priority, Priority::P2);
        assert_eq!(new.risk, Risk::Safe);
        assert!(new.labels.is_empty());
        assert!(new.parent.is_none());
        assert!(new.source.is_none());
        assert!(new.scope.is_empty());
        assert!(new.body.is_empty());
        assert!(new.goal.is_empty());
        assert!(new.plan.is_empty());
        assert!(new.acceptance.is_empty());
        assert!(
            serde_json::from_str::<NewTask>(r#"{"title":"A task","kind":"bug"}"#)
                .is_err()
        );

        let query: ListQuery = serde_json::from_str("{}").unwrap();
        assert_eq!(serde_json::to_value(query).unwrap(), serde_json::json!({}));
        let patch: TaskPatch = serde_json::from_str("{}").unwrap();
        assert!(patch.body.is_none());
        assert!(patch.grade.is_none());
        assert_eq!(serde_json::to_value(patch).unwrap(), serde_json::json!({}));
        let approve: ApproveRequest =
            serde_json::from_str(r#"{"version":1}"#).unwrap();
        assert_eq!(approve.version, 1);
        let scope: ScopeRequest =
            serde_json::from_str(r#"{"version":1,"reason":"A new boundary."}"#)
                .unwrap();
        assert!(scope.add.is_empty());
        assert!(scope.remove.is_empty());
        let move_request: MoveRequest =
            serde_json::from_str(r#"{"version":1,"status":"ready","stage":null}"#)
                .unwrap();
        assert!(move_request.reason.is_none());
        assert!(move_request.max_attempts.is_none());
        assert!(move_request.baseline.is_none());
        assert!(move_request.max_in_progress.is_none());
        assert!(move_request.overlap_reason.is_none());
        let link: LinkRequest =
            serde_json::from_str(r#"{"version":1,"to":"a2b3","kind":"blocks"}"#)
                .unwrap();
        assert!(!link.remove);
    }

    /// A request from before parallel tasks carried neither new field: it
    /// still reads, with no limit and no reason, and goes back on the wire
    /// unchanged. A limit of zero is a value the caller sends on purpose,
    /// kept apart from an absent one.
    #[test]
    fn an_older_move_request_reads_as_unlimited_and_round_trips_unchanged() {
        use serde_json::json;

        let old =
            json!({"version": 1, "status": "in-progress", "stage": "implement"});
        let request: MoveRequest = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(request.max_in_progress, None);
        assert_eq!(request.overlap_reason, None);
        assert_eq!(serde_json::to_value(request).unwrap(), old);

        let unlimited: MoveRequest = serde_json::from_value(
            json!({"version": 1, "status": "in-progress", "max_in_progress": 0}),
        )
        .unwrap();
        assert_eq!(unlimited.max_in_progress, Some(0));
        let limited: MoveRequest = serde_json::from_value(json!({
            "version": 1, "status": "in-progress",
            "max_in_progress": 2, "overlap_reason": "Seams only."
        }))
        .unwrap();
        assert_eq!(limited.max_in_progress, Some(2));
        assert_eq!(limited.overlap_reason.as_deref(), Some("Seams only."));
    }

    #[test]
    fn parallel_work_types_round_trip_and_keep_their_wire_shape() {
        use serde_json::json;

        let files = vec!["src/lib.rs".into(), "src/new.rs".into()];
        round_trip(&FilesRequest {
            files: files.clone(),
        });
        round_trip(&FilesReply {
            task: "k7f3".into(),
            files: files.clone(),
        });
        assert_eq!(
            serde_json::to_value(FilesRequest {
                files: files.clone()
            })
            .unwrap(),
            json!({"files": ["src/lib.rs", "src/new.rs"]})
        );
        // `files` is required: leaving the key out must not clear the set.
        assert!(
            serde_json::from_value::<FilesRequest>(json!({})).is_err(),
            "an absent list is not an empty one"
        );
        round_trip(&FilesRequest { files: Vec::new() });

        let conflict = Conflict {
            a: "a2b3".into(),
            b: "k7f3".into(),
            paths: vec!["src/lib.rs".into()],
        };
        round_trip(&conflict);
        assert_eq!(
            serde_json::to_value(&conflict).unwrap(),
            json!({"a": "a2b3", "b": "k7f3", "paths": ["src/lib.rs"]})
        );
        round_trip(&ConflictsReply {
            conflicts: vec![conflict],
        });
        round_trip(&ConflictsReply {
            conflicts: Vec::new(),
        });

        let data = OverlapEventData {
            reason: "The edits do not meet.".into(),
            with: vec!["a2b3".into()],
            paths: vec!["src/lib.rs".into()],
        };
        round_trip(&data);
        let wire = json!({
            "reason": "The edits do not meet.",
            "with": ["a2b3"],
            "paths": ["src/lib.rs"]
        });
        assert_eq!(serde_json::to_value(&data).unwrap(), wire);

        // Both new kinds ride a timeline event; `owner` needs no data and
        // `overlap` carries the reason.
        let owner: TaskEvent = serde_json::from_value(json!({
            "id": "event-2", "task": "k7f3", "at": 1_700_000_000_003_i64,
            "actor": "worker-1", "kind": "owner"
        }))
        .unwrap();
        assert_eq!(owner.kind, EventKind::Owner);
        assert!(owner.data.is_null());
        let overlap: TaskEvent = serde_json::from_value(json!({
            "id": "event-3", "task": "a2b3", "at": 1_700_000_000_004_i64,
            "actor": "worker-1", "kind": "overlap", "data": wire
        }))
        .unwrap();
        assert_eq!(overlap.kind, EventKind::Overlap);
        let read: OverlapEventData =
            serde_json::from_value(overlap.data.clone()).unwrap();
        assert_eq!(read, data);
    }

    #[test]
    fn file_paths_are_canonical_project_relative_paths() {
        for path in [
            "src/lib.rs",
            "a",
            "docs/new.md",
            "deep/er/and/deepest.txt",
            "with space/é.md",
        ] {
            assert!(valid_file_path(path), "{path}");
        }
        let longest = format!("a/{}.rs", "b".repeat(MAX_FILE_PATH - 5));
        assert_eq!(longest.chars().count(), MAX_FILE_PATH);
        assert!(valid_file_path(&longest), "exactly at the limit");
        for path in [
            "",
            "/src/lib.rs",
            "src/../lib.rs",
            "../lib.rs",
            "./lib.rs",
            "src/./lib.rs",
            "src//lib.rs",
            "src/",
            "a/..",
            ".",
            "..",
        ] {
            assert!(!valid_file_path(path), "{path:?}");
        }
        let over = format!("a/{}.rs", "b".repeat(MAX_FILE_PATH - 4));
        assert_eq!(over.chars().count(), MAX_FILE_PATH + 1);
        assert!(!valid_file_path(&over), "one past the limit");
    }

    #[test]
    fn a_file_set_is_bounded_canonical_and_distinct() {
        assert!(valid_files(&[]), "an empty set clears the task's files");
        assert!(
            valid_files(&["b.rs".into(), "a.rs".into()]),
            "the order is the caller's"
        );
        assert!(
            !valid_files(&["a.rs".into(), "a.rs".into()]),
            "no two the same"
        );
        assert!(!valid_files(&["a.rs".into(), "/b.rs".into()]));
        assert!(!valid_files(&["a.rs".into(), "b/../c.rs".into()]));
        assert!(!valid_files(&["".into()]));

        let many: Vec<String> =
            (0..MAX_FILES).map(|n| format!("src/{n}.rs")).collect();
        assert!(valid_files(&many), "exactly at the limit");
        let mut too_many = many;
        too_many.push("src/extra.rs".into());
        assert!(!valid_files(&too_many), "one file past the limit");
    }

    #[test]
    fn event_body_and_data_default_to_empty_and_null() {
        let event: TaskEvent = serde_json::from_str(
            r#"{"id":"event-1","task":"k7f3","at":1,"actor":"orch","kind":"created"}"#,
        )
        .unwrap();
        assert!(event.body.is_empty());
        assert!(event.data.is_null());
        let json = serde_json::to_value(event).unwrap();
        assert_eq!(json["body"], "");
        assert!(json.get("data").is_none(), "{json}");
    }

    #[test]
    fn comment_kinds_are_exactly_the_human_readable_events() {
        for kind in [
            EventKind::Comment,
            EventKind::Report,
            EventKind::Review,
            EventKind::Remark,
        ] {
            assert!(kind.is_comment(), "{kind}");
        }
        for kind in [
            EventKind::Approval,
            EventKind::Created,
            EventKind::Set,
            EventKind::Transition,
            EventKind::DraftApproved,
            EventKind::Scope,
            EventKind::Blocked,
            EventKind::Dropped,
            EventKind::Accepted,
            EventKind::Owner,
            EventKind::Overlap,
        ] {
            assert!(!kind.is_comment(), "{kind}");
        }
    }

    #[test]
    fn task_ids_are_four_lowercase_base32_characters() {
        for id in ["k7f3", "a234", "zzzz", "2222", "7777"] {
            assert!(valid_task_id(id), "{id}");
        }
        for id in [
            "", "abc", "abcde", "K7f3", "k7f-", "k7f1", "k7f8", "k7f0", "éabc",
        ] {
            assert!(!valid_task_id(id), "{id}");
        }
    }
}

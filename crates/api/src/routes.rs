//! Bodies of the HTTP routes. The CLI and server are released together, so
//! there is no route versioning.
//!
//! - `GET /status` → [`Status`]
//! - `GET /health` → [`Health`]
//! - `GET /project` → [`Project`](crate::trust::Project) (needs the root header)
//! - `POST /project/reset` → [`Project`](crate::trust::Project): drops the
//!   project's cache (needs the root header)
//! - `GET /projects` → [`ProjectList`](crate::project::ProjectList)
//! - `GET /projects/{slug}` →
//!   [`Project`](crate::project::Project)
//! - `POST /projects/{slug}/set` [`ProjectPatch`](crate::project::ProjectPatch)
//!   → [`Project`](crate::project::Project)
//! - `POST /decide` [`DecideRequest`] → [`DecideResponse`]
//! - `POST /code/stats` [`CodeStatsRequest`] → [`CodeStats`] (needs the
//!   root header)
//! - `POST /shutdown` → [`Shutdown`]: the server stops gracefully
//! - `POST /events/reindex` → [`Reindex`]: rebuilds the event table
//!   from the JSONL files; needs no header
//! - `GET /export` → [`Export`](crate::export::Export): the trusted root's
//!   project, or every project with `?all=true`, or one stored project with
//!   `?project=<slug>`
//! - `POST /import` [`ImportRequest`](crate::export::ImportRequest) →
//!   [`ImportResponse`](crate::export::ImportResponse)
//! - the task routes ([`TASKS`] and the constants after it): stored tasks,
//!   their history, and links; every one needs the root header. A task `{id}`
//!   path segment accepts a short id or a project-scoped slug.
//! - the mail routes ([`MAIL_SEND`] and the constants after it): the agents'
//!   mailbox; every one needs the root header and the agent header. The two
//!   read-only watch routes ([`MAIL_THREADS`] and [`MAIL_THREAD_DETAIL`])
//!   show every thread of the caller's project without changing anything.
//!
//! Every error is an HTTP status plus an [`ErrorBody`].

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::trust::Project;

pub const STATUS: &str = "/status";
pub const HEALTH: &str = "/health";
pub const PROJECT: &str = "/project";
pub const PROJECT_RESET: &str = "/project/reset";
/// `GET`: every stored project ([`ProjectList`](crate::project::ProjectList)).
pub const PROJECTS: &str = "/projects";
/// `GET`: one stored project by slug.
pub const PROJECT_RECORD: &str = "/projects/{slug}";
/// `POST`: patch one stored project's editable metadata.
pub const PROJECT_SET: &str = "/projects/{slug}/set";
/// `POST`: rename one stored project
/// ([`RenameProject`](crate::project::RenameProject) →
/// [`ProjectRenamed`](crate::project::ProjectRenamed)).
pub const PROJECT_RENAME: &str = "/projects/{slug}/rename";
pub const DECIDE: &str = "/decide";
pub const CODE_STATS: &str = "/code/stats";
pub const SHUTDOWN: &str = "/shutdown";
/// `POST`: rebuild the event table from the JSONL files in `~/.specdev/logs/`.
pub const EVENTS_REINDEX: &str = "/events/reindex";
/// `GET`: a portable store backup. By default only the trusted root's
/// project is included; `?all=true` takes every project and
/// `?project=<slug>` one stored project by name.
pub const EXPORT: &str = "/export";
/// `POST`: restore an [`Export`](crate::export::Export), with optional
/// `dry_run` and `replace` controls.
pub const IMPORT: &str = "/import";

pub const MAIL_SEND: &str = "/mail/send";
/// `GET`: the message, its thread, and the thread's message count. Marks the
/// message seen for the reader.
pub const MAIL_MESSAGE: &str = "/mail/message/{id}";
/// `GET`: the thread, its messages oldest first, and the ids the reader had
/// not seen. Marks the thread seen for the reader.
pub const MAIL_THREAD: &str = "/mail/thread/{id}";
/// `GET` with the optional query `?wait=<secs>` (at most [`MAX_WAIT`]):
/// open threads with messages the reader hasn't seen.
pub const MAIL_INBOX: &str = "/mail/inbox";
pub const MAIL_CLOSE: &str = "/mail/close";
/// `GET`: every thread of the caller's project, open and closed, newest
/// activity first; read-only, marks nothing seen.
pub const MAIL_THREADS: &str = "/mail/threads";
/// `GET`: one thread of the caller's project with all its messages, oldest
/// first; read-only, marks nothing seen.
pub const MAIL_THREAD_DETAIL: &str = "/mail/threads/{id}";

/// `POST`: create a task ([`NewTask`](crate::task::NewTask)) and return the
/// stored [`Task`](crate::task::Task). `GET`: list tasks matching an optional
/// [`ListQuery`](crate::task::ListQuery).
pub const TASKS: &str = "/tasks";
/// `GET`: one task and its links ([`TaskView`](crate::task::TaskView)). The
/// optional `?fields=a,b` limits which task fields are returned.
pub const TASK: &str = "/tasks/{id}";
/// `POST`: patch editable fields if the supplied version is current
/// ([`SetRequest`](crate::task::SetRequest)).
pub const TASK_SET: &str = "/tasks/{id}/set";
/// `POST`: mark the draft approved if the supplied version is current
/// ([`ApproveRequest`](crate::task::ApproveRequest)).
pub const TASK_APPROVE: &str = "/tasks/{id}/approve";
/// `POST`: delete a done or dropped task with its events and links if the
/// supplied version is current ([`DeleteRequest`](crate::task::DeleteRequest)).
pub const TASK_DELETE: &str = "/tasks/{id}/delete";
/// `POST`: change implementation scope with a reason if the supplied version
/// is current ([`ScopeRequest`](crate::task::ScopeRequest)).
pub const TASK_SCOPE: &str = "/tasks/{id}/scope";
/// `POST`: change status and optionally stage if the supplied version is
/// current ([`MoveRequest`](crate::task::MoveRequest)).
pub const TASK_MOVE: &str = "/tasks/{id}/move";
/// `POST`: append a comment, report, review, or remark
/// ([`CommentRequest`](crate::task::CommentRequest)).
pub const TASK_COMMENT: &str = "/tasks/{id}/comment";
/// `GET`: the task's history ([`TaskEvents`](crate::task::TaskEvents)).
pub const TASK_EVENTS: &str = "/tasks/{id}/events";
/// `POST`: add or remove a task link if the supplied version is current
/// ([`LinkRequest`](crate::task::LinkRequest)).
pub const TASK_LINK: &str = "/tasks/{id}/link";
/// `POST`: replace the files the task plans to change with the whole set of
/// a [`FilesRequest`](crate::task::FilesRequest) and answer with a
/// [`FilesReply`](crate::task::FilesReply). `GET`: that reply for the stored
/// set.
pub const TASK_FILES: &str = "/tasks/{id}/files";
/// `GET`: the pairs of the caller's open tasks that share a file, as a
/// [`ConflictsReply`](crate::task::ConflictsReply). The optional
/// `?task=<id>` limits the list to the pairs that include that task, named
/// as in a `{id}` segment.
pub const TASK_CONFLICTS: &str = "/tasks/conflicts";

/// `MAIL_MESSAGE` for one message.
pub fn mail_message(id: &str) -> String {
    format!("{MAIL_MESSAGE_HEAD}{id}")
}

/// `MAIL_THREAD` for one thread.
pub fn mail_thread(id: &str) -> String {
    format!("{MAIL_THREAD_HEAD}{id}")
}

/// `MAIL_THREAD_DETAIL` for one thread.
pub fn mail_thread_detail(id: &str) -> String {
    format!("{MAIL_THREAD_DETAIL_HEAD}{id}")
}

const MAIL_MESSAGE_HEAD: &str = "/mail/message/";
const MAIL_THREAD_HEAD: &str = "/mail/thread/";
const MAIL_THREAD_DETAIL_HEAD: &str = "/mail/threads/";

/// The orchestrator's name: it reads and writes every thread of the project
/// and is the only one who closes them.
pub const ORCHESTRATOR: &str = "orch";

/// Longest message body, in characters (not bytes).
pub const MAX_BODY: usize = 2_000;

/// Longest thread subject and task reference, in characters.
pub const MAX_SUBJECT: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    /// `specdev-server` crate version.
    pub version: String,
    /// The decision backend in the pre-0.3 shape, kept so older CLIs keep
    /// parsing; new clients read [`decider`](Self::decider).
    pub model: Model,
    /// The hosted decider. Absent from servers before 0.3.0.
    #[serde(default)]
    pub decider: Option<Decider>,
    pub queue: Queue,
    /// The project for the root header, when one was sent and resolved.
    pub project: Option<Project>,
    /// Why there is no project; status itself never fails on identity.
    pub project_error: Option<String>,
    /// The cache. Absent from servers that don't report one.
    #[serde(default)]
    pub cache: Option<Cache>,
    /// The configured store, without contacting it. Absent when unconfigured
    /// and from servers that predate store identity reporting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<StoreIdentity>,
    /// A fresh probe of the configured store. Older servers omit it; clients
    /// keep reading [`store`](Self::store) for compatibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_health: Option<StoreHealth>,
    /// The server's binary was replaced or removed since this process
    /// started, as after a reinstall: the running server is still the old
    /// build. Left out when false; servers before it omit it, and clients
    /// read that as false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
}

/// Server and store health. The route answers 200 even when the store is
/// unavailable; the CLI turns the component states into its exit status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Health {
    pub version: String,
    /// Seconds since this server process started serving.
    pub uptime_s: u64,
    pub store: StoreHealth,
    /// Configuration and usage of the hosted decider. Reading this never
    /// places a decision call.
    pub decider: Decider,
    /// The server's binary was replaced or removed since this process
    /// started, as after a reinstall: the running server is still the old
    /// build. Left out when false; servers before it omit it, and clients
    /// read that as false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
}

/// Where the configured task store lives. Credentials, URL paths, and query
/// strings are deliberately absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoreIdentity {
    pub endpoint: String,
    pub namespace: String,
    pub database: String,
    pub auth_level: StoreAuthLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoreAuthLevel {
    Root,
    Namespace,
    Database,
}

/// Whether the server can reach its remote task store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum StoreHealth {
    Connected {
        endpoint: String,
        namespace: String,
        database: String,
        auth_level: StoreAuthLevel,
        version: String,
        round_trip_ms: f64,
    },
    Unconfigured,
    Error {
        message: String,
    },
}

/// The in-memory cache: empty after every server start.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cache {
    /// Projects seen since the server started.
    pub projects: u64,
    /// Source files with cached code stats, over all projects.
    pub files: u64,
    /// Functions in those files.
    pub functions: u64,
    /// Files parsed since the server started; a request served from the
    /// cache leaves it unchanged.
    #[serde(default)]
    pub parses: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shutdown {
    pub stopping: bool,
}

/// `POST /events/reindex`: what a rebuild read. The table is a copy of
/// the JSONL files, so rebuilding it changes no result.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reindex {
    /// JSONL files read.
    pub files: u64,
    /// Events stored.
    pub events: u64,
    /// Lines that are no events: written before the envelope, blank, or
    /// longer than the server reads.
    pub skipped: u64,
    /// Events the store refused one by one, and were passed over.
    pub failed: u64,
    /// How long the rebuild took.
    pub ms: u64,
}

/// Files or directories to analyze, relative to the directory in the root
/// header (the caller's working directory). Directories are walked for
/// `.rs` files, skipping `target/` and dot-directories.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeStatsRequest {
    pub paths: Vec<String>,
}

/// Raw per-function metrics; thresholds are the caller's business.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeStats {
    pub files: Vec<FileMetrics>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileMetrics {
    /// Spelled relative to the caller's working directory, as requested.
    pub path: String,
    pub functions: Vec<FnMetrics>,
    /// Why the file has no metrics: unreadable, not Rust, or a parse error.
    pub parse_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FnMetrics {
    pub name: String,
    /// First line of the fn item, 1-based.
    pub line: u32,
    /// Cyclomatic complexity.
    pub complexity: u32,
    /// Deepest chain of if/loop/match blocks.
    pub nesting: u32,
    /// Lines of the fn item, first to last.
    pub length: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Model {
    /// `ready` when a decider is configured, `absent` otherwise.
    pub state: String,
    /// The backend: `openrouter`.
    pub device: String,
    /// A decision call is running right now.
    pub active: bool,
    /// Always 0 since 0.3.0; there is no local model to load.
    pub loads: usize,
    /// Always 0 since 0.3.0; there is no local model to load.
    pub load_ms: f64,
    /// Time the last call waited in the queue.
    pub queue_wait_ms: f64,
    /// Duration of the last call.
    pub inference_ms: f64,
    pub error: Option<String>,
}

/// The hosted Jev decider: pinned model, whether the server found its key,
/// and what it has spent this run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decider {
    /// OpenRouter model id, pinned (not the `-latest` alias).
    pub model: String,
    /// `OPENROUTER_API_KEY` was set when the server started.
    pub configured: bool,
    /// A decision call is running right now.
    pub active: bool,
    /// Calls since the server started.
    pub calls: u64,
    /// Duration of the last call in ms.
    pub last_ms: f64,
    /// Mean duration of completed calls this run, in ms.
    #[serde(default)]
    pub avg_ms: f64,
    /// `usage.cost` of the last call, in USD.
    pub last_cost_usd: f64,
    /// Sum of `usage.cost` over this run, in USD.
    pub total_cost_usd: f64,
    /// The last upstream error, cleared by a successful call.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Queue {
    /// Decide requests waiting for the worker.
    pub waiting: usize,
    pub capacity: usize,
    pub timeout_s: u64,
}

/// A Jev request: a state string plus up to 8 questions, each
/// `{"type": "boolean"|"choice"|"score", "instructions", "criteria"}`.
/// The type names are specdev's; the server maps `boolean` to the hosted
/// model's `noul`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecideRequest {
    pub state: String,
    pub questions: Value,
}

/// Per question id: `{type, probabilities, top, confidence, legend?, score?}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecideResponse {
    pub answers: Map<String, Value>,
}

/// A thread: the mailbox. Its participants are qualified agent addresses;
/// `task` is a short task id in the thread's project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    /// Six characters: `t` plus five base32.
    pub id: String,
    /// The trusted project's slug.
    pub project: String,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub participants: Vec<String>,
    pub status: ThreadStatus,
    pub created_by: String,
    /// Milliseconds since the Unix epoch; strictly increasing, so it orders
    /// records.
    pub created: i64,
    pub updated: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThreadStatus {
    Open,
    Closed,
}

impl ThreadStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
        }
    }
}

/// One message in a thread. `from` and a non-empty `to` are qualified agent
/// addresses; an empty `to` means all participants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Six characters: `m` plus five base32.
    pub id: String,
    pub project: String,
    /// The thread's id.
    pub thread: String,
    pub from: String,
    pub to: String,
    pub kind: MessageKind,
    /// At most [`MAX_BODY`] characters.
    pub body: String,
    /// The message this one answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    /// Milliseconds since the Unix epoch; strictly increasing.
    pub created: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    #[default]
    Prompt,
    Report,
    Question,
    Answer,
    Note,
}

impl MessageKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Report => "report",
            Self::Question => "question",
            Self::Answer => "answer",
            Self::Note => "note",
        }
    }
}

/// `POST /mail/send`. With `thread`, the message goes into that thread
/// and `subject` and `task` stay empty; without one, the message starts a
/// new thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SendRequest {
    /// The recipient: `name` for this project or `name@slug`; added to the
    /// thread's participants.
    pub to: String,
    pub body: String,
    #[serde(default)]
    pub kind: MessageKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// New thread only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subject: String,
    /// New thread only: a short task id in the recipient's project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
}

/// `GET /mail/message/{id}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageView {
    pub message: Message,
    pub thread: Thread,
    /// Messages in the thread, this one included.
    pub count: usize,
}

/// `POST /mail/send`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sent {
    pub id: String,
    pub thread: String,
}

/// `GET /mail/thread/{id}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadView {
    pub thread: Thread,
    /// Oldest first.
    pub messages: Vec<Message>,
    /// The ids in `messages` the reader had not seen. The call marks the
    /// whole thread seen.
    pub unseen: Vec<String>,
}

/// An open thread with messages the reader hasn't seen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InboxThread {
    pub thread: Thread,
    pub unseen: usize,
    /// The newest message the reader hasn't seen.
    pub latest: String,
}

/// `GET /mail/inbox`: newest activity first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Inbox {
    pub threads: Vec<InboxThread>,
}

/// `GET /mail/threads`: every thread of the caller's project, newest
/// activity first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadList {
    pub threads: Vec<ThreadSummary>,
}

/// One thread in the read-only list: the fields the watch view shows, with
/// its message count and last activity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadSummary {
    /// Six characters: `t` plus five base32.
    pub id: String,
    pub subject: String,
    /// Qualified agent addresses.
    pub participants: Vec<String>,
    /// Messages in the thread.
    pub count: usize,
    /// Last activity, in milliseconds since the Unix epoch.
    pub updated: i64,
    pub status: ThreadStatus,
}

/// `GET /mail/threads/{id}`: the thread and all its messages, oldest first.
/// Reading it marks nothing seen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadDetail {
    pub thread: Thread,
    /// Oldest first.
    pub messages: Vec<Message>,
}

/// Longest `wait` of the inbox's long poll, in seconds.
pub const MAX_WAIT: u64 = 3_600;

/// `POST /mail/close`: `orch` only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CloseRequest {
    pub thread: String,
}

/// Whether `name` is a valid agent name: `[a-z0-9-]{1,32}`. Names are
/// coordination, not security.
pub fn valid_agent(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
        })
}

/// Whether `address` is a bare agent name or `name@slug`. A bare name is
/// local to the caller's project; a qualified name uses [`crate::project::valid_slug`].
pub fn valid_address(address: &str) -> bool {
    if valid_agent(address) {
        return true;
    }
    address.split_once('@').is_some_and(|(name, slug)| {
        valid_agent(name) && crate::project::valid_slug(slug)
    })
}

/// Whether `id` has the shape of a mail id: the kind's prefix plus five
/// base32 characters.
pub fn valid_mail_id(kind: char, id: &str) -> bool {
    id.len() == 6
        && id.starts_with(kind)
        && id[1..]
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorDetail {
    /// One of the [`code`] constants.
    pub code: String,
    pub message: String,
}

/// Error codes, each with its HTTP status.
pub mod code {
    /// 400: malformed request, header, or path.
    pub const BAD_REQUEST: &str = "bad_request";
    /// 403: the root header names no trusted project.
    pub const UNTRUSTED: &str = "untrusted";
    /// 403: the agent may see the thread but not do this; `close` is for
    /// `orch`.
    pub const FORBIDDEN: &str = "forbidden";
    /// 404: no such route, or no such record visible to the caller; the
    /// server may be older or newer than the client.
    pub const NOT_FOUND: &str = "not_found";
    /// 422: the body parsed but breaks a limit or rule.
    pub const INVALID: &str = "invalid_request";
    /// 409: stale task version; the message names the current version.
    pub const CONFLICT: &str = "conflict";
    /// 500: inference failed on a loaded model.
    pub const INTERNAL: &str = "internal";
    /// 503 with `Retry-After`: the decide queue is full.
    pub const BUSY: &str = "busy";
    /// 503: no `OPENROUTER_API_KEY`, so the server has no decider.
    pub const DECIDER_UNCONFIGURED: &str = "decider_unconfigured";
    /// 502: the hosted decider refused or failed the request.
    pub const UPSTREAM: &str = "upstream";
    /// 504: the request waited past the server deadline.
    pub const DEADLINE: &str = "deadline";
    /// 503: no `SURREALDB_*` settings, so the server has no task store.
    pub const STORE_UNCONFIGURED: &str = "store_unconfigured";
    /// 502: the remote task store refused or failed the request.
    pub const STORE: &str = "store";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_health_uses_a_tagged_state() {
        let connected: StoreHealth = serde_json::from_str(
            r#"{"state":"connected","endpoint":"ws://db.example:8000","namespace":"specdev","database":"tasks","auth_level":"root","version":"4.0.1","round_trip_ms":12.5}"#,
        )
        .unwrap();
        assert_eq!(
            connected,
            StoreHealth::Connected {
                endpoint: "ws://db.example:8000".into(),
                namespace: "specdev".into(),
                database: "tasks".into(),
                auth_level: StoreAuthLevel::Root,
                version: "4.0.1".into(),
                round_trip_ms: 12.5,
            }
        );
        assert_eq!(
            serde_json::from_str::<StoreHealth>(r#"{"state":"unconfigured"}"#)
                .unwrap(),
            StoreHealth::Unconfigured
        );
        assert_eq!(
            serde_json::to_value(StoreHealth::Unconfigured).unwrap(),
            serde_json::json!({"state": "unconfigured"})
        );
        assert_eq!(
            serde_json::from_str::<StoreHealth>(
                r#"{"state":"error","message":"offline"}"#
            )
            .unwrap(),
            StoreHealth::Error {
                message: "offline".into()
            }
        );
    }

    #[test]
    fn status_from_a_server_without_a_cache_still_parses() {
        let old = r#"{"version":"0.1.0","model":{"state":"absent","device":"cpu","active":false,"loads":0,"load_ms":0.0,"queue_wait_ms":0.0,"inference_ms":0.0,"error":null},"queue":{"waiting":0,"capacity":8,"timeout_s":30},"project":null,"project_error":null}"#;
        let status: Status = serde_json::from_str(old).unwrap();
        assert!(status.cache.is_none());
        assert!(status.decider.is_none(), "pre-0.3 server");
        assert!(status.store.is_none(), "pre-store-identity server");
        assert!(status.store_health.is_none(), "pre-store-health server");
        assert!(!status.stale, "pre-stale-flag server");
    }

    /// Older clients ignore an unknown field and older servers omit this
    /// one; either way `stale` reads as false until the server sets it.
    #[test]
    fn stale_is_left_out_when_false_and_reads_as_false_when_absent() {
        let mut health: Health = serde_json::from_str(
            r#"{"version":"0.3.0","uptime_s":3,"store":{"state":"unconfigured"},"decider":{"model":"jev","configured":false,"active":false,"calls":0,"last_ms":0.0,"last_cost_usd":0.0,"total_cost_usd":0.0,"error":null}}"#,
        )
        .unwrap();
        assert!(!health.stale, "a server from before the flag");

        let mut status: Status = serde_json::from_str(
            r#"{"version":"0.3.0","model":{"state":"absent","device":"openrouter","active":false,"loads":0,"load_ms":0.0,"queue_wait_ms":0.0,"inference_ms":0.0,"error":null},"queue":{"waiting":0,"capacity":8,"timeout_s":30},"project":null,"project_error":null,"stale":false}"#,
        )
        .unwrap();
        assert!(
            serde_json::to_value(&health)
                .unwrap()
                .get("stale")
                .is_none()
                && serde_json::to_value(&status)
                    .unwrap()
                    .get("stale")
                    .is_none(),
            "false is not sent"
        );

        health.stale = true;
        status.stale = true;
        assert_eq!(serde_json::to_value(&health).unwrap()["stale"], true);
        assert_eq!(serde_json::to_value(&status).unwrap()["stale"], true);
    }

    #[test]
    fn decider_from_a_server_without_average_latency_still_parses() {
        let decider: Decider = serde_json::from_str(
            r#"{"model":"jev","configured":true,"active":false,"calls":2,"last_ms":812.0,"last_cost_usd":0.0,"total_cost_usd":0.0,"error":null}"#,
        )
        .unwrap();
        assert_eq!(decider.avg_ms, 0.0);
    }

    fn thread() -> Thread {
        Thread {
            id: "tabcde".into(),
            project: "p".into(),
            subject: "Unit 2".into(),
            task: Some("task-store/2".into()),
            participants: vec!["orch".into(), "coder".into()],
            status: ThreadStatus::Open,
            created_by: "orch".into(),
            created: 1_700_000_000_000,
            updated: 1_700_000_000_001,
        }
    }

    #[test]
    fn a_rebuild_is_reported_in_the_wire_shape() {
        let report = Reindex {
            files: 2,
            events: 3,
            skipped: 1944,
            failed: 0,
            ms: 340,
        };
        let wire = serde_json::json!({
            "files": 2, "events": 3, "skipped": 1944, "failed": 0, "ms": 340
        });
        assert_eq!(serde_json::to_value(report).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<Reindex>(wire.clone()).unwrap(),
            report
        );
        assert_eq!(serde_json::to_value(Reindex::default()).unwrap()["ms"], 0);
    }

    #[test]
    fn thread_keeps_its_optional_fields_out_of_the_wire_when_empty() {
        let json = serde_json::to_value(thread()).unwrap();
        assert_eq!(json["task"], "task-store/2");
        assert_eq!(json["status"], "open");
        let mut bare = thread();
        bare.task = None;
        let json = serde_json::to_value(&bare).unwrap();
        assert!(json.get("task").is_none(), "{json}");
        assert_eq!(
            serde_json::from_value::<Thread>(serde_json::to_value(&bare).unwrap())
                .unwrap(),
            bare
        );
    }

    #[test]
    fn send_request_defaults_kind_and_treats_empty_subject_as_absent() {
        let request: SendRequest =
            serde_json::from_str(r#"{"to":"coder","body":"go"}"#).unwrap();
        assert_eq!(request.kind, MessageKind::Prompt);
        assert_eq!(request.subject, "");
        assert!(request.thread.is_none());

        let sent: Sent =
            serde_json::from_str(r#"{"id":"mabc12","thread":"tabcde"}"#).unwrap();
        assert_eq!(sent.thread, "tabcde");
    }

    #[test]
    fn agent_names_are_short_lowercase_words() {
        for name in ["orch", "coder", "coder-2", "a", "0-x"] {
            assert!(valid_agent(name), "{name}");
        }
        for name in ["", "Coder", "coder 2", "coder_2", "x/y", "é"] {
            assert!(!valid_agent(name), "{name}");
        }
        assert!(!valid_agent(&"a".repeat(33)));
        assert!(valid_agent(&"a".repeat(32)));
    }

    #[test]
    fn addresses_are_bare_names_or_names_with_valid_project_slugs() {
        for address in ["orch", "worker-1", "worker-1@specdev", "a@0", "x@a--b"] {
            assert!(valid_address(address), "{address}");
        }
        for address in [
            "",
            "Coder",
            "worker@Specdev",
            "worker@-specdev",
            "worker@specdev-",
            "worker@spec_dev",
            "worker@",
            "@specdev",
            "worker@specdev@other",
            &format!("{}@specdev", "a".repeat(33)),
        ] {
            assert!(!valid_address(address), "{address}");
        }
    }

    #[test]
    fn mail_ids_carry_their_kind_prefix() {
        assert!(valid_mail_id('t', "tabcde"));
        assert!(valid_mail_id('m', "m23456"));
        for bad in [
            "mabcde", "tabcd", "tabcdef", "t1bcde", "tAbcde", "tabcd-", "t abc",
        ] {
            assert!(!valid_mail_id('t', bad), "{bad}");
        }
        assert!(!valid_mail_id('m', "tabcde"));
    }
}

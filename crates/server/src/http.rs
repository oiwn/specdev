//! The HTTP routes. Every error is an HTTP status plus
//! `{"error": {"code", "message"}}` (see `specdev_api::routes::code`).

use std::collections::HashSet;
use std::ops::Deref;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use axum::body::Body;
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Extension, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use specdev_api::calllog;
use specdev_api::export::{Export, ImportRequest, ImportResponse};
use specdev_api::project::{
    Project as StoredProject, ProjectList, ProjectPatch, ProjectRenamed,
    RenameProject,
};
use specdev_api::routes::{
    self, CloseRequest, DecideRequest, ErrorBody, ErrorDetail, Inbox, MessageView,
    Reindex, SendRequest, Sent, ThreadDetail, ThreadList, ThreadView, code,
};
use specdev_api::task::{
    ApproveRequest, CommentRequest, Conflict, ConflictsReply, DeleteReply,
    DeleteRequest, FilesReply, FilesRequest, LinkRequest, ListQuery, MoveRequest,
    NewTask, ScopeRequest, SetRequest, Task, TaskEvent, TaskEvents, TaskList,
};
use specdev_api::trust::{self, IdentityError, Project};
use tokio::sync::{Mutex, Notify};

use crate::code::CodeError;
use crate::database::Database;
use crate::decide::DecideError;
use crate::events::{EventError, Reader};
use crate::export::{TransferError, export_store, import_store};
use crate::mail::{
    Caller, MailError, MailRepo, NewThread, Post, check_message_id, check_name,
    check_new_thread, check_post_input, check_thread_id,
};
use crate::project::{ProjectError, ProjectRepo, check_patch, check_slug};
use crate::store::Store;
use crate::task::{
    TaskError, TaskRepo, TaskView, check_approve, check_comment, check_fields,
    check_files, check_link_request, check_list, check_move,
    check_name as check_task_name, check_new_task, check_scope_request, check_set,
    position, task_from_view,
};
use crate::telemetry::{self, Failure, Trace};
use crate::worker::Inference;

/// Request bodies above this are refused before parsing.
const BODY_LIMIT: usize = 65_536;
/// A portable backup may contain hundreds of task bodies. Only `/import`
/// gets this larger limit; every other route keeps [`BODY_LIMIT`].
const IMPORT_BODY_LIMIT: usize = 32 * 1024 * 1024;
/// A task's file set may name thousands of paths, which is past
/// [`BODY_LIMIT`] long before the API's own cap. Only `POST` on
/// [`routes::TASK_FILES`] gets this larger limit.
const FILES_BODY_LIMIT: usize = 16 * 1024 * 1024;

/// How often a waiting inbox asks the store again.
const INBOX_RECHECK: Duration = Duration::from_secs(1);

/// Shared by every route; every part is a cheap clone of a shared handle.
#[derive(Clone)]
pub struct App {
    pub inference: Inference,
    pub store: Store,
    pub database: Database,
    /// The mailbox: the remote store, or plain maps in the socket tests.
    pub mail: Arc<dyn MailRepo>,
    /// Stored project metadata in the same remote store.
    pub projects: Arc<dyn ProjectRepo>,
    /// Stored tasks, their history, links, and files in the same remote store.
    pub tasks: Arc<dyn TaskRepo>,
    /// Slugs successfully ensured in this process.
    pub(crate) ensured_projects: Arc<Mutex<HashSet<String>>>,
    /// Telemetry: the background reader of the event logs, and the rebuild.
    pub events: Arc<Reader>,
    pub started: Instant,
    /// The binary this process runs from, as it was at startup; `None` when
    /// it could not be found, and then the server never reports itself
    /// stale.
    pub exe: Option<Binary>,
    /// Notified by `POST /shutdown`; `serve` waits on it.
    pub shutdown: Arc<Notify>,
}

/// The executable this process runs from, as it was at startup, kept to tell
/// when the file has changed since. A reinstall replaces the binary on disk
/// while the running server keeps the old code, and nothing else shows it:
/// version numbers don't move between dev rebuilds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binary {
    path: PathBuf,
    /// What the file was at startup.
    stamp: Stamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    /// The inode: a replacement that kept the modification time is still a
    /// different file.
    inode: u64,
}

impl Binary {
    /// The running executable, or `None` when its path or metadata cannot be
    /// read: a server that cannot say never says it is stale.
    pub fn current() -> Option<Self> {
        Self::at(&std::env::current_exe().ok()?)
    }

    fn at(path: &std::path::Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            path: path.to_path_buf(),
            stamp: Stamp {
                modified: meta.modified().ok()?,
                inode: meta.ino(),
            },
        })
    }

    /// Whether the file at the recorded path changed since startup: a
    /// different modification time or inode (touched, replaced, or
    /// reinstalled), or gone. A stat that fails for any other reason says
    /// nothing and counts as not stale.
    pub fn stale(&self) -> bool {
        match std::fs::metadata(&self.path) {
            Ok(meta) => {
                meta.modified().is_ok_and(|at| at != self.stamp.modified)
                    || meta.ino() != self.stamp.inode
            }
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        }
    }
}

impl App {
    /// Whether the binary on disk changed since this process started.
    pub fn stale(&self) -> bool {
        self.exe.as_ref().is_some_and(Binary::stale)
    }

    /// Ensure the caller's project once per process. The lock spans the write
    /// so concurrent first requests cannot both try to create the record.
    async fn ensure_project(&self, slug: &str) -> Result<(), ProjectError> {
        let mut ensured = self.ensured_projects.lock().await;
        if ensured.contains(slug) {
            return Ok(());
        }
        self.projects.ensure(slug, slug).await?;
        ensured.insert(slug.into());
        Ok(())
    }
}

pub fn router(app: App) -> Router {
    Router::new()
        .route(routes::STATUS, get(status))
        .route(routes::HEALTH, get(health))
        .route(routes::PROJECT, get(project))
        .route(routes::PROJECT_RESET, post(reset))
        .route(routes::PROJECTS, get(project_list))
        .route(routes::PROJECT_RECORD, get(project_get))
        .route(routes::PROJECT_SET, post(project_set))
        .route(routes::PROJECT_RENAME, post(project_rename))
        .route(routes::DECIDE, post(decide))
        .route(routes::CODE_STATS, post(code_stats))
        .route(routes::MAIL_SEND, post(mail_send))
        .route(routes::MAIL_MESSAGE, get(mail_message))
        .route(routes::MAIL_THREAD, get(mail_thread))
        .route(routes::MAIL_INBOX, get(mail_inbox))
        .route(routes::MAIL_CLOSE, post(mail_close))
        .route(routes::MAIL_THREADS, get(mail_threads))
        .route(routes::MAIL_THREAD_DETAIL, get(mail_thread_detail))
        .route(routes::TASKS, post(task_create).get(task_list))
        .route(routes::TASK, get(task_get))
        .route(routes::TASK_SET, post(task_set))
        .route(routes::TASK_DELETE, post(task_delete))
        .route(routes::TASK_APPROVE, post(task_approve))
        .route(routes::TASK_SCOPE, post(task_scope))
        .route(routes::TASK_MOVE, post(task_move))
        .route(routes::TASK_COMMENT, post(task_comment))
        .route(routes::TASK_EVENTS, get(task_history))
        .route(routes::TASK_LINK, post(task_link))
        .route(
            routes::TASK_FILES,
            post(task_set_files)
                .get(task_files)
                .layer(DefaultBodyLimit::max(FILES_BODY_LIMIT)),
        )
        .route(routes::TASK_CONFLICTS, get(task_conflicts))
        .route(routes::EVENTS_REINDEX, post(events_reindex))
        .route(routes::EXPORT, get(export_route))
        .route(
            routes::IMPORT,
            post(import_route).layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT)),
        )
        .route(routes::SHUTDOWN, post(shutdown))
        .fallback(not_found)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(middleware::from_fn(log))
        .with_state(app)
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
    retry_after: Option<u64>,
}

impl ApiError {
    fn new(
        status: StatusCode,
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            retry_after: None,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: ErrorDetail {
                code: self.code.into(),
                message: self.message,
            },
        };
        let mut response = (self.status, Json(body)).into_response();
        if let Some(seconds) = self.retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}

impl From<IdentityError> for ApiError {
    fn from(error: IdentityError) -> Self {
        let (status, code) = match error {
            IdentityError::Missing
            | IdentityError::NotAbsolute(_)
            | IdentityError::DotSegment(_) => {
                (StatusCode::BAD_REQUEST, code::BAD_REQUEST)
            }
            IdentityError::NotTrusted { .. }
            | IdentityError::NotProject { .. }
            | IdentityError::NotGit(_) => (StatusCode::FORBIDDEN, code::UNTRUSTED),
            IdentityError::TrustFile(_) | IdentityError::InvalidSlug { .. } => {
                (StatusCode::INTERNAL_SERVER_ERROR, code::INTERNAL)
            }
        };
        Self::new(status, code, error.to_string())
    }
}

impl From<DecideError> for ApiError {
    fn from(error: DecideError) -> Self {
        let message = error.to_string();
        match error {
            DecideError::Invalid(_) => {
                Self::new(StatusCode::UNPROCESSABLE_ENTITY, code::INVALID, message)
            }
            DecideError::Busy => Self {
                retry_after: Some(1),
                ..Self::new(StatusCode::SERVICE_UNAVAILABLE, code::BUSY, message)
            },
            DecideError::Deadline => {
                Self::new(StatusCode::GATEWAY_TIMEOUT, code::DEADLINE, message)
            }
            DecideError::Unconfigured(_) => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                code::DECIDER_UNCONFIGURED,
                message,
            ),
            DecideError::Upstream(_) => {
                Self::new(StatusCode::BAD_GATEWAY, code::UPSTREAM, message)
            }
            DecideError::Internal(_) => Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                code::INTERNAL,
                message,
            ),
        }
    }
}

impl From<CodeError> for ApiError {
    fn from(error: CodeError) -> Self {
        let message = error.to_string();
        match error {
            CodeError::Path(_) => {
                Self::new(StatusCode::BAD_REQUEST, code::BAD_REQUEST, message)
            }
            CodeError::Internal(_) => Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                code::INTERNAL,
                message,
            ),
        }
    }
}

impl From<JsonRejection> for ApiError {
    fn from(rejection: JsonRejection) -> Self {
        let status = match rejection {
            JsonRejection::JsonDataError(_) => StatusCode::UNPROCESSABLE_ENTITY,
            _ => StatusCode::BAD_REQUEST,
        };
        let code = if status == StatusCode::BAD_REQUEST {
            code::BAD_REQUEST
        } else {
            code::INVALID
        };
        Self::new(status, code, rejection.body_text())
    }
}

impl ApiError {
    /// The error the API answers a failed mail operation with.
    fn mail(error: &MailError) -> Self {
        let message = error.to_string();
        match error {
            MailError::NotFound(_) => {
                Self::new(StatusCode::NOT_FOUND, code::NOT_FOUND, message)
            }
            MailError::Invalid(_) => {
                Self::new(StatusCode::UNPROCESSABLE_ENTITY, code::INVALID, message)
            }
            MailError::Forbidden(_) => {
                Self::new(StatusCode::FORBIDDEN, code::FORBIDDEN, message)
            }
            MailError::Unconfigured => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                code::STORE_UNCONFIGURED,
                message,
            ),
            MailError::Store(_) => {
                Self::new(StatusCode::BAD_GATEWAY, code::STORE, message)
            }
        }
    }
}

impl From<MailError> for ApiError {
    fn from(error: MailError) -> Self {
        Self::mail(&error)
    }
}

/// A mail event records the error the client got: the same status and code.
impl From<&MailError> for Failure {
    fn from(error: &MailError) -> Self {
        let error = ApiError::mail(error);
        Self {
            status: error.status.as_u16(),
            code: error.code,
        }
    }
}

impl From<TaskError> for ApiError {
    fn from(error: TaskError) -> Self {
        let message = error.to_string();
        let (status, code) = match error {
            TaskError::NotFound(_) => (StatusCode::NOT_FOUND, code::NOT_FOUND),
            TaskError::Invalid(_) | TaskError::NotClosed(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
            }
            TaskError::Conflict { .. } => (StatusCode::CONFLICT, code::CONFLICT),
            TaskError::Unconfigured => {
                (StatusCode::SERVICE_UNAVAILABLE, code::STORE_UNCONFIGURED)
            }
            TaskError::Store(_) => (StatusCode::BAD_GATEWAY, code::STORE),
        };
        Self::new(status, code, message)
    }
}

impl From<ProjectError> for ApiError {
    fn from(error: ProjectError) -> Self {
        let message = error.to_string();
        let (status, code) = match error {
            ProjectError::NotFound(_) => (StatusCode::NOT_FOUND, code::NOT_FOUND),
            ProjectError::Invalid(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
            }
            ProjectError::Conflict(_) => (StatusCode::CONFLICT, code::CONFLICT),
            ProjectError::Unconfigured => {
                (StatusCode::SERVICE_UNAVAILABLE, code::STORE_UNCONFIGURED)
            }
            ProjectError::Store(_) => (StatusCode::BAD_GATEWAY, code::STORE),
        };
        Self::new(status, code, message)
    }
}

impl From<ProjectError> for TaskError {
    fn from(error: ProjectError) -> Self {
        match error {
            ProjectError::NotFound(message) => Self::NotFound(message),
            ProjectError::Invalid(message) | ProjectError::Conflict(message) => {
                Self::Invalid(message)
            }
            ProjectError::Unconfigured => Self::Unconfigured,
            ProjectError::Store(message) => Self::Store(message),
        }
    }
}

impl From<ProjectError> for MailError {
    fn from(error: ProjectError) -> Self {
        match error {
            ProjectError::NotFound(message) => Self::NotFound(message),
            ProjectError::Invalid(message) | ProjectError::Conflict(message) => {
                Self::Invalid(message)
            }
            ProjectError::Unconfigured => Self::Unconfigured,
            ProjectError::Store(message) => Self::Store(message),
        }
    }
}

impl From<TransferError> for ApiError {
    fn from(error: TransferError) -> Self {
        let message = error.to_string();
        let (status, code) = match error {
            TransferError::Format(_) | TransferError::Invalid(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
            }
            TransferError::Conflict(_) => (StatusCode::CONFLICT, code::CONFLICT),
            TransferError::Unconfigured => {
                (StatusCode::SERVICE_UNAVAILABLE, code::STORE_UNCONFIGURED)
            }
            TransferError::Store(_) => (StatusCode::BAD_GATEWAY, code::STORE),
        };
        Self::new(status, code, message)
    }
}

impl From<EventError> for ApiError {
    fn from(error: EventError) -> Self {
        let message = error.to_string();
        match error {
            EventError::Unconfigured => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                code::STORE_UNCONFIGURED,
                message,
            ),
            EventError::Store(_) => {
                Self::new(StatusCode::BAD_GATEWAY, code::STORE, message)
            }
            EventError::Read { .. } => Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                code::INTERNAL,
                message,
            ),
        }
    }
}

/// The agent behind a mail request: the `specdev-agent` header, refused
/// when missing or not a valid name.
fn agent(headers: &HeaderMap) -> Result<String, ApiError> {
    let Some(name) = header_text(headers, specdev_api::AGENT_HEADER) else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            code::BAD_REQUEST,
            "missing specdev-agent header; call the server through the specdev CLI with --as <name> or SPECDEV_AGENT",
        ));
    };
    if !routes::valid_agent(&name) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            code::BAD_REQUEST,
            format!("specdev-agent must match [a-z0-9-]{{1,32}}; got {name:?}"),
        ));
    }
    Ok(name)
}

/// The project (from the root header) and the agent of a mail request:
/// the scope of every mail operation.
struct Identity {
    project: Project,
    agent: String,
}

impl Identity {
    fn caller(&self) -> Caller<'_> {
        Caller {
            project: &self.project.id,
            name: &self.agent,
        }
    }
}

fn mail_caller(app: &App, headers: &HeaderMap) -> Result<Identity, ApiError> {
    Ok(Identity {
        project: known_project(app, headers)?,
        agent: agent(headers)?,
    })
}

/// The actor of a task request. Unlike mail, tasks may be worked by the
/// operator: a missing agent header names `operator`.
fn task_actor(headers: &HeaderMap) -> Result<String, ApiError> {
    let actor = header_text(headers, specdev_api::AGENT_HEADER)
        .unwrap_or_else(|| specdev_api::event::OPERATOR.to_string());
    if !routes::valid_agent(&actor) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            code::BAD_REQUEST,
            format!("specdev-agent must match [a-z0-9-]{{1,32}}; got {actor:?}"),
        ));
    }
    Ok(actor)
}

/// The project and actor every task operation is scoped to.
#[derive(Clone, Copy)]
struct TaskCaller<'a> {
    project: &'a str,
    actor: &'a str,
}

/// A moved task plus the position it came from. Flattening keeps every old
/// task response field in place and adds `from` without changing old clients.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct MoveResponse {
    #[serde(flatten)]
    task: Task,
    from: String,
}

impl Deref for MoveResponse {
    type Target = Task;

    fn deref(&self) -> &Self::Target {
        &self.task
    }
}

fn task_identity(
    app: &App,
    headers: &HeaderMap,
) -> Result<(Project, String), ApiError> {
    Ok((known_project(app, headers)?, task_actor(headers)?))
}

/// The scope `GET /export` asks for. Only the caller's own project is scoped
/// by the caller's folder; the other two are read from any folder, trusted
/// or not.
#[derive(Debug, PartialEq, Eq)]
enum ExportScope {
    /// The trusted caller's project.
    Caller,
    /// `?all=true`: every stored project.
    All,
    /// `?project=<slug>`: one stored project.
    Project(String),
}

/// The scope `GET /export` names: the caller's project by default, every
/// project only for `?all=true`, or one project for `?project=<slug>`. The
/// closed query vocabulary catches a typo that would otherwise widen a
/// backup; the two selectors are refused together rather than resolved one
/// way or the other.
fn export_query(query: Option<&str>) -> Result<ExportScope, ApiError> {
    let mut all = None;
    let mut project = None;
    for (name, value) in query_pairs(query)? {
        match name.as_str() {
            "all" => {
                if all.is_some() {
                    return Err(bad_query("`all` is given more than once"));
                }
                all = Some(match value.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => {
                        return Err(bad_query("`all` must be `true` or `false`"));
                    }
                });
            }
            "project" => {
                if project.is_some() {
                    return Err(bad_query("`project` is given more than once"));
                }
                project = Some(value);
            }
            _ => {
                return Err(bad_query(format!(
                    "unknown query parameter `{name}`; export takes `all` and `project` only"
                )));
            }
        }
    }
    match (project, all) {
        (Some(_), Some(true)) => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            code::INVALID,
            "`project` and `all=true` name different scopes; pass one of them",
        )),
        (Some(slug), _) => Ok(ExportScope::Project(slug)),
        (None, all) => Ok(if all.unwrap_or(false) {
            ExportScope::All
        } else {
            ExportScope::Caller
        }),
    }
}

/// `?fields=a,b` on a task read. Unknown query parameters are refused rather
/// than silently changing what a projection means.
fn fields_param(query: Option<&str>) -> Result<Option<Vec<String>>, ApiError> {
    let mut fields = None;
    for (name, value) in query_pairs(query)? {
        if name != "fields" {
            return Err(bad_query(format!(
                "unknown query parameter `{name}`; a task read takes `fields` only"
            )));
        }
        if fields.is_some() {
            return Err(bad_query("`fields` is given more than once"));
        }
        fields = Some(value.split(',').map(str::to_string).collect());
    }
    Ok(fields)
}

/// `?task=<id>` on the conflicts read: that task's id or slug, or none for
/// every pair. Like `fields`, a closed vocabulary, and an empty value is no
/// id rather than every task.
fn conflicts_query(query: Option<&str>) -> Result<Option<String>, ApiError> {
    let mut task = None;
    for (name, value) in query_pairs(query)? {
        if name != "task" {
            return Err(bad_query(format!(
                "unknown query parameter `{name}`; the conflicts read takes `task` only"
            )));
        }
        if task.is_some() {
            return Err(bad_query("`task` is given more than once"));
        }
        if value.is_empty() {
            return Err(bad_query("`task` is empty; pass a task id or slug"));
        }
        task = Some(value);
    }
    Ok(task)
}

/// Parse the closed list-filter vocabulary without another dependency. A
/// malformed query is a bad request; a value outside an enum or number is an
/// invalid request, like the same value in a JSON body.
fn list_query(query: Option<&str>) -> Result<ListQuery, ApiError> {
    let mut parsed = ListQuery {
        status: None,
        kind: None,
        priority: None,
        label: None,
        assignee: None,
        updated_since: None,
    };
    for (name, value) in query_pairs(query)? {
        match name.as_str() {
            "status" => {
                set_query(&mut parsed.status, parse_query(&name, &value)?, &name)?
            }
            "kind" => {
                set_query(&mut parsed.kind, parse_query(&name, &value)?, &name)?
            }
            "priority" => {
                set_query(&mut parsed.priority, parse_query(&name, &value)?, &name)?
            }
            "label" => set_query(&mut parsed.label, value, &name)?,
            "assignee" => set_query(&mut parsed.assignee, value, &name)?,
            "updated_since" => set_query(
                &mut parsed.updated_since,
                parse_query(&name, &value)?,
                &name,
            )?,
            _ => {
                return Err(bad_query(format!(
                    "unknown query parameter `{name}`; task list takes status, kind, priority, label, assignee, or updated_since"
                )));
            }
        }
    }
    Ok(parsed)
}

fn set_query<T>(
    slot: &mut Option<T>,
    value: T,
    name: &str,
) -> Result<(), ApiError> {
    if slot.replace(value).is_some() {
        return Err(bad_query(format!("`{name}` is given more than once")));
    }
    Ok(())
}

fn parse_query<T>(name: &str, value: &str) -> Result<T, ApiError>
where
    T: std::str::FromStr,
    <T as std::str::FromStr>::Err: std::fmt::Display,
{
    value.parse().map_err(|error| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            code::INVALID,
            format!("invalid query parameter `{name}`: {error}"),
        )
    })
}

fn bad_query(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, code::BAD_REQUEST, message)
}

/// Query pairs, form-decoded (`+` is a space and `%XX` is a byte). Values are
/// still validated by the repository; decoding only keeps the HTTP boundary
/// from turning an encoded valid name into a different invalid one.
fn query_pairs(query: Option<&str>) -> Result<Vec<(String, String)>, ApiError> {
    let mut pairs = Vec::new();
    for pair in query
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty())
    {
        let (name, value) = pair.split_once('=').ok_or_else(|| {
            bad_query(format!("the query `{pair}` is not `name=value`"))
        })?;
        pairs.push((query_decode(name)?, query_decode(value)?));
    }
    Ok(pairs)
}

fn query_decode(value: &str) -> Result<String, ApiError> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'+' => {
                decoded.push(b' ');
                at += 1;
            }
            b'%' => {
                let high =
                    bytes.get(at + 1).and_then(|byte| hex(*byte)).ok_or_else(
                        || bad_query("a query escape is not two hex digits"),
                    )?;
                let low =
                    bytes.get(at + 2).and_then(|byte| hex(*byte)).ok_or_else(
                        || bad_query("a query escape is not two hex digits"),
                    )?;
                decoded.push(high * 16 + low);
                at += 3;
            }
            byte => {
                decoded.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(decoded)
        .map_err(|_| bad_query("a query value is not UTF-8 after decoding"))
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// The inbox's `wait` query parameter, in whole seconds: `?wait=<secs>`,
/// or none. Parsed by hand, like the task routes' queries.
fn wait_param(query: Option<&str>) -> Result<u64, ApiError> {
    let bad = |message: String| {
        ApiError::new(StatusCode::BAD_REQUEST, code::BAD_REQUEST, message)
    };
    let mut wait = None;
    for pair in query
        .into_iter()
        .flat_map(|query| query.split('&'))
        .filter(|pair| !pair.is_empty())
    {
        let (name, value) = pair.split_once('=').ok_or_else(|| {
            bad(format!("the inbox query `{pair}` is not `wait=<secs>`"))
        })?;
        if name != "wait" {
            return Err(bad(format!(
                "unknown query parameter `{name}`; the inbox takes `wait` only"
            )));
        }
        if wait.is_some() {
            return Err(bad("`wait` is given more than once".into()));
        }
        wait =
            Some(value.parse().map_err(|_| {
                bad("`wait` must be a whole number of seconds".into())
            })?);
    }
    Ok(wait.unwrap_or(0))
}

/// The project for the root header. Reads the trust file per request, so
/// `specdev init` takes effect without a restart.
fn resolve_project(headers: &HeaderMap) -> Result<Project, IdentityError> {
    let header = match headers.get(specdev_api::ROOT_HEADER) {
        None => None,
        Some(value) => Some(
            value
                .to_str()
                .map_err(|_| IdentityError::NotAbsolute("<non-UTF-8>".into()))?,
        ),
    };
    trust::load_trusted(&trust::trust_file())
        .and_then(|trusted| trust::resolve(header, &trusted))
}

/// Resolve the project and record it in the cache.
fn known_project(app: &App, headers: &HeaderMap) -> Result<Project, IdentityError> {
    let project = resolve_project(headers)?;
    app.store.touch(&project);
    Ok(project)
}

/// Status never fails on identity: it reports the project or why there is
/// none, so the CLI can show both.
async fn status(
    State(app): State<App>,
    headers: HeaderMap,
) -> Json<routes::Status> {
    let (project, project_error) = match headers.get(specdev_api::ROOT_HEADER) {
        None => (None, None),
        Some(_) => match known_project(&app, &headers) {
            Ok(project) => (Some(project), None),
            Err(error) => (None, Some(error.to_string())),
        },
    };
    let store = app.database.identity();
    let store_health = app.database.health().await;
    Json(routes::Status {
        version: env!("CARGO_PKG_VERSION").into(),
        model: app.inference.model(),
        decider: Some(app.inference.decider()),
        queue: app.inference.queue(),
        project,
        project_error,
        cache: Some(app.store.counts()),
        store,
        store_health: Some(store_health),
        stale: app.stale(),
    })
}

/// Server liveness plus a real round trip to the task store. Store failures
/// are data in a 200 response so one call always reports both components.
async fn health(State(app): State<App>) -> Json<routes::Health> {
    Json(routes::Health {
        version: env!("CARGO_PKG_VERSION").into(),
        uptime_s: app.started.elapsed().as_secs(),
        store: app.database.health().await,
        decider: app.inference.decider(),
        stale: app.stale(),
    })
}

async fn project(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<Project>, ApiError> {
    Ok(Json(known_project(&app, &headers)?))
}

/// Drop the project's cache; it rebuilds on the next request.
async fn reset(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<Project>, ApiError> {
    let project = resolve_project(&headers)?;
    app.store.reset(&project.id);
    tracing::info!(project = %project.id, "project cache reset");
    Ok(Json(project))
}

/// `GET /projects`: every stored project. The trusted root is ensured
/// before the first project-store request in this process.
async fn project_list(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<ProjectList>, ApiError> {
    let project = known_project(&app, &headers)?;
    Ok(Json(list_projects(&app, &project.id).await?))
}

/// `GET /projects/{slug}`: any stored project, not only the caller's.
async fn project_get(
    State(app): State<App>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Result<Json<StoredProject>, ApiError> {
    let project = known_project(&app, &headers)?;
    Ok(Json(get_project(&app, &project.id, &slug).await?))
}

/// `POST /projects/{slug}/set`: patch editable project metadata.
async fn project_set(
    State(app): State<App>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    body: Result<Json<ProjectPatch>, JsonRejection>,
) -> Result<Json<StoredProject>, ApiError> {
    let project = known_project(&app, &headers)?;
    let Json(patch) = body?;
    Ok(Json(set_project(&app, &project.id, &slug, patch).await?))
}

/// `POST /projects/{slug}/rename`: move a stored project to a new slug.
async fn project_rename(
    State(app): State<App>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    body: Result<Json<RenameProject>, JsonRejection>,
) -> Result<Json<ProjectRenamed>, ApiError> {
    known_project(&app, &headers)?;
    let Json(request) = body?;
    Ok(Json(
        rename_project(&app, &slug, &request.to, request.dry_run).await?,
    ))
}

async fn list_projects(app: &App, caller: &str) -> Result<ProjectList, ApiError> {
    app.ensure_project(caller).await?;
    Ok(ProjectList {
        projects: app.projects.list().await?,
    })
}

async fn get_project(
    app: &App,
    caller: &str,
    slug: &str,
) -> Result<StoredProject, ApiError> {
    check_slug(slug)?;
    app.ensure_project(caller).await?;
    Ok(app.projects.get(slug).await?)
}

async fn set_project(
    app: &App,
    caller: &str,
    slug: &str,
    patch: ProjectPatch,
) -> Result<StoredProject, ApiError> {
    check_slug(slug)?;
    check_patch(&patch)?;
    app.ensure_project(caller).await?;
    Ok(app.projects.update(slug, patch).await?)
}

/// The caller's project is not ensured: after a folder rename the caller is
/// usually the target, and ensuring it would create the record the rename
/// refuses. Slugs are checked before the store is named.
async fn rename_project(
    app: &App,
    from: &str,
    to: &str,
    dry_run: bool,
) -> Result<ProjectRenamed, ApiError> {
    check_slug(from)?;
    check_slug(to)?;
    Ok(app.projects.rename(from, to, dry_run).await?)
}

/// `GET /export`: the caller's project by default, every stored project
/// only when asked for `?all=true`, or the one stored project that
/// `?project=<slug>` names. Only the first is scoped by the caller's
/// folder, so only there is a trusted root required. The other two are the
/// scope by themselves and are read from any folder: the socket is the
/// user's own, and they ask for nothing of the caller's.
async fn export_route(
    State(app): State<App>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Export>, ApiError> {
    match export_query(uri.query())? {
        ExportScope::Caller => {
            let project = known_project(&app, &headers)?;
            export_scope(&app, &project.id).await
        }
        ExportScope::All => export_all(&app).await,
        ExportScope::Project(slug) => export_project(&app, &slug).await,
    }
}

/// The caller's project: the route operation once identity is resolved.
/// Keeping this separate lets the scenario test the same scoping path
/// without process-global trust state.
async fn export_scope(app: &App, project: &str) -> Result<Json<Export>, ApiError> {
    app.ensure_project(project).await?;
    Ok(Json(export_store(&app.database, Some(project)).await?))
}

/// `?all=true`: every stored project. Like a named export, a pure read that
/// creates no record: a backup is no reason for one.
async fn export_all(app: &App) -> Result<Json<Export>, ApiError> {
    Ok(Json(export_store(&app.database, None).await?))
}

/// `?project=<slug>`: a pure read of one stored project. The slug is checked
/// before the store is named, and the record must exist: an unknown project
/// is 404, never an empty export. Nothing is created, neither the named
/// project nor the caller's: a backup is no reason for a record.
async fn export_project(app: &App, slug: &str) -> Result<Json<Export>, ApiError> {
    check_slug(slug)?;
    app.projects.get(slug).await?;
    Ok(Json(export_store(&app.database, Some(slug)).await?))
}

/// `POST /import`: restore a portable backup. The file names every project
/// it writes, so the caller's folder is no part of the request and no root
/// is resolved: the import runs from any folder, as the socket is the user's
/// own. No project record is ensured either, so a dry run creates no row.
async fn import_route(
    State(app): State<App>,
    body: Result<Json<ImportRequest>, JsonRejection>,
) -> Result<Json<ImportResponse>, ApiError> {
    let Json(request) = body?;
    Ok(Json(import_store(&app.database, &request).await?))
}

async fn decide(
    State(app): State<App>,
    body: Result<Json<DecideRequest>, JsonRejection>,
) -> Result<Json<routes::DecideResponse>, ApiError> {
    let Json(request) = body?;
    Ok(Json(app.inference.decide(request).await?))
}

/// Rust code stats for paths spelled relative to the caller's working
/// directory (the root header), served from the per-file cache.
async fn code_stats(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<routes::CodeStatsRequest>, JsonRejection>,
) -> Result<Json<routes::CodeStats>, ApiError> {
    let project = known_project(&app, &headers)?;
    let Json(request) = body?;
    // `known_project` accepted the header, so it is present and valid.
    let base = header_text(&headers, specdev_api::ROOT_HEADER).unwrap_or_default();
    let stats =
        crate::code::stats(&app.store, &project, base.trim().into(), request.paths)
            .await?;
    Ok(Json(stats))
}

/// Stop the server gracefully: this reply and requests in flight finish
/// first. Anyone who can reach the user-only socket may ask.
async fn shutdown(State(app): State<App>) -> Json<routes::Shutdown> {
    tracing::info!("shutdown requested");
    app.shutdown.notify_one();
    Json(routes::Shutdown { stopping: true })
}

/// `POST /mail/send`: a new thread, or a message into an existing one.
async fn mail_send(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
    body: Result<Json<SendRequest>, JsonRejection>,
) -> Result<Json<Sent>, ApiError> {
    let caller = mail_caller(&app, &headers)?;
    let Json(request) = body?;
    Ok(Json(send(&app, &trace, caller.caller(), request).await?))
}

/// `GET /mail/message/{id}`: the message, then seen for the reader.
async fn mail_message(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
) -> Result<Json<MessageView>, ApiError> {
    let who = mail_caller(&app, &headers)?;
    Ok(Json(show(&app, &trace, who.caller(), &id).await?))
}

/// `GET /mail/thread/{id}`: the thread with what was unseen, then the
/// whole thread seen for the reader.
async fn mail_thread(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
) -> Result<Json<ThreadView>, ApiError> {
    let who = mail_caller(&app, &headers)?;
    Ok(Json(read_thread(&app, &trace, who.caller(), &id).await?))
}

/// `GET /mail/inbox`: open threads with unseen messages. With the query
/// `wait=<secs>`, the store is asked again every second until something
/// arrives, the wait ends, or the server shuts down; the decide deadline
/// never bounds it.
async fn mail_inbox(
    State(app): State<App>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<Inbox>, ApiError> {
    let who = mail_caller(&app, &headers)?;
    let wait = wait_param(uri.query())?;
    if wait > routes::MAX_WAIT {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            code::BAD_REQUEST,
            format!("wait must be 0..={} seconds", routes::MAX_WAIT),
        ));
    }
    Ok(Json(poll_inbox(&app, who.caller(), wait).await?))
}

/// `POST /mail/close`: `orch` only.
async fn mail_close(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
    body: Result<Json<CloseRequest>, JsonRejection>,
) -> Result<Json<routes::Thread>, ApiError> {
    let who = mail_caller(&app, &headers)?;
    let Json(request) = body?;
    Ok(Json(
        close_thread(&app, &trace, who.caller(), &request.thread).await?,
    ))
}

/// `GET /mail/threads`: every thread of the caller's project, open and
/// closed, newest activity first. Read-only.
async fn mail_threads(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
) -> Result<Json<ThreadList>, ApiError> {
    let who = mail_caller(&app, &headers)?;
    Ok(Json(all_threads(&app, &trace, who.caller()).await?))
}

/// `GET /mail/threads/{id}`: one thread with all its messages, oldest
/// first. Read-only.
async fn mail_thread_detail(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
) -> Result<Json<ThreadDetail>, ApiError> {
    let who = mail_caller(&app, &headers)?;
    Ok(Json(thread_detail(&app, &trace, who.caller(), &id).await?))
}

/// What `POST /mail/send` does, once the caller is known. A message into
/// an existing thread carries no subject or task. Each operation leaves one
/// event, built from what was asked and what came back.
async fn send(
    app: &App,
    trace: &Trace,
    caller: Caller<'_>,
    request: SendRequest,
) -> Result<Sent, ApiError> {
    let message = match request.thread {
        Some(thread) => {
            if !request.subject.is_empty() || request.task.is_some() {
                return Err(MailError::Invalid(
                    "a message into an existing thread takes no subject or task"
                        .into(),
                )
                .into());
            }
            let post = Post {
                thread,
                to: request.to,
                kind: request.kind,
                body: request.body,
                reply_to: request.reply_to,
            };
            // The repository takes its own copy.
            trace
                .recorded(
                    async {
                        check_post_input(&caller, &post)?;
                        app.ensure_project(caller.project).await?;
                        app.mail.post(caller, post.clone()).await
                    },
                    |result| telemetry::posted(&post, result),
                )
                .await?
                .message
        }
        None => {
            let new = NewThread {
                to: request.to,
                subject: request.subject,
                task: request.task,
                kind: request.kind,
                body: request.body,
            };
            trace
                .recorded(
                    async {
                        check_new_thread(&caller, &new)?;
                        app.ensure_project(caller.project).await?;
                        app.mail.create_thread(caller, new.clone()).await
                    },
                    |result| telemetry::created(&new, result),
                )
                .await?
        }
    };
    Ok(Sent {
        id: message.id,
        thread: message.thread,
    })
}

/// What `GET /mail/message/{id}` does: the message, then seen.
async fn show(
    app: &App,
    trace: &Trace,
    caller: Caller<'_>,
    id: &str,
) -> Result<MessageView, ApiError> {
    check_message_id(id)?;
    app.ensure_project(caller.project).await?;
    let view = app.mail.message(caller, id).await?;
    let (thread, through) = (&view.message.thread, view.message.created);
    trace
        .recorded(app.mail.mark_seen(caller, thread, through), |_| {
            telemetry::seen(thread, through)
        })
        .await?;
    Ok(view)
}

/// What `GET /mail/thread/{id}` does: the thread with what was unseen,
/// then the whole thread seen.
async fn read_thread(
    app: &App,
    trace: &Trace,
    caller: Caller<'_>,
    id: &str,
) -> Result<ThreadView, ApiError> {
    check_thread_id(id)?;
    app.ensure_project(caller.project).await?;
    let view = app.mail.thread(caller, id).await?;
    if let Some(through) = view.messages.last().map(|message| message.created) {
        trace
            .recorded(app.mail.mark_seen(caller, id, through), |_| {
                telemetry::seen(id, through)
            })
            .await?;
    }
    Ok(view)
}

/// What `GET /mail/threads` does: every thread of the caller's project,
/// without ensuring the project or moving any cursor. Leaves one
/// `mail.list_threads` event under the caller.
async fn all_threads(
    app: &App,
    trace: &Trace,
    caller: Caller<'_>,
) -> Result<ThreadList, ApiError> {
    Ok(trace
        .recorded(
            async {
                check_name(caller.name, "the caller")?;
                Ok(ThreadList {
                    threads: app.mail.list_threads(caller).await?,
                })
            },
            telemetry::listed,
        )
        .await?)
}

/// What `GET /mail/threads/{id}` does: one thread and all its messages,
/// without ensuring the project or moving any cursor. Leaves one
/// `mail.read_thread` event under the caller.
async fn thread_detail(
    app: &App,
    trace: &Trace,
    caller: Caller<'_>,
    id: &str,
) -> Result<ThreadDetail, ApiError> {
    Ok(trace
        .recorded(
            async {
                check_thread_id(id)?;
                check_name(caller.name, "the caller")?;
                app.mail.thread_detail(caller, id).await
            },
            |result| telemetry::read(id, result),
        )
        .await?)
}

/// What `GET /mail/inbox` does: ask until something new arrives, `wait`
/// seconds pass, or the server shuts down (which ends the poll at once).
async fn poll_inbox(
    app: &App,
    caller: Caller<'_>,
    wait: u64,
) -> Result<Inbox, ApiError> {
    check_name(caller.name, "the caller")?;
    app.ensure_project(caller.project).await?;
    let deadline = Instant::now() + Duration::from_secs(wait);
    let threads = loop {
        let threads = tokio::select! {
            _ = app.shutdown.notified() => return Ok(Inbox { threads: Vec::new() }),
            found = app.mail.inbox(caller) => found?,
        };
        if !threads.is_empty() || Instant::now() >= deadline {
            break threads;
        }
        tokio::select! {
            _ = app.shutdown.notified() => return Ok(Inbox { threads: Vec::new() }),
            _ = tokio::time::sleep(INBOX_RECHECK) => {}
        }
    };
    Ok(Inbox { threads })
}

/// What `POST /mail/close` does.
async fn close_thread(
    app: &App,
    trace: &Trace,
    caller: Caller<'_>,
    thread: &str,
) -> Result<routes::Thread, ApiError> {
    Ok(trace
        .recorded(
            async {
                check_thread_id(thread)?;
                check_name(caller.name, "the caller")?;
                app.ensure_project(caller.project).await?;
                app.mail.close(caller, thread).await
            },
            |_| telemetry::closed(thread),
        )
        .await?)
}

/// `POST /tasks`: create a draft in the trusted project.
async fn task_create(
    State(app): State<App>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
    body: Result<Json<NewTask>, JsonRejection>,
) -> Result<Json<Task>, ApiError> {
    let (project, actor) = task_identity(&app, &headers)?;
    let Json(request) = body?;
    let caller = TaskCaller {
        project: &project.id,
        actor: &actor,
    };
    Ok(Json(create_task(&app, &trace, caller, request).await?))
}

/// `GET /tasks`: tasks matching all supplied filters.
async fn task_list(
    State(app): State<App>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<TaskList>, ApiError> {
    let (project, _) = task_identity(&app, &headers)?;
    let query = list_query(uri.query())?;
    Ok(Json(TaskList {
        tasks: list_tasks(&app, &project.id, query).await?,
    }))
}

/// `GET /tasks/{id}`: the task and its links, optionally projected.
async fn task_get(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<TaskView>, ApiError> {
    let (project, _) = task_identity(&app, &headers)?;
    let fields = fields_param(uri.query())?;
    Ok(Json(
        get_task(&app, &project.id, &id, fields.as_deref()).await?,
    ))
}

/// `POST /tasks/{id}/set`: patch fields at the supplied version.
async fn task_set(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
    body: Result<Json<SetRequest>, JsonRejection>,
) -> Result<Json<Task>, ApiError> {
    let (project, actor) = task_identity(&app, &headers)?;
    let Json(request) = body?;
    let caller = TaskCaller {
        project: &project.id,
        actor: &actor,
    };
    Ok(Json(set_fields(&app, &trace, caller, &id, request).await?))
}

/// `POST /tasks/{id}/delete`: remove a closed task at the supplied version.
async fn task_delete(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Result<Json<DeleteRequest>, JsonRejection>,
) -> Result<Json<DeleteReply>, ApiError> {
    let (project, actor) = task_identity(&app, &headers)?;
    let Json(request) = body?;
    app.ensure_project(&project.id).await?;
    let id = app
        .tasks
        .delete(&project.id, &actor, &id, request.version)
        .await?;
    Ok(Json(DeleteReply { id }))
}

/// `POST /tasks/{id}/approve`: mark a draft approved at the supplied
/// version.
async fn task_approve(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
    body: Result<Json<ApproveRequest>, JsonRejection>,
) -> Result<Json<Task>, ApiError> {
    let (project, actor) = task_identity(&app, &headers)?;
    let Json(request) = body?;
    let caller = TaskCaller {
        project: &project.id,
        actor: &actor,
    };
    Ok(Json(
        approve_task(&app, &trace, caller, &id, request).await?,
    ))
}

/// `POST /tasks/{id}/scope`: change implementation scope with a reason at
/// the supplied version.
async fn task_scope(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
    body: Result<Json<ScopeRequest>, JsonRejection>,
) -> Result<Json<Task>, ApiError> {
    let (project, actor) = task_identity(&app, &headers)?;
    let Json(request) = body?;
    let caller = TaskCaller {
        project: &project.id,
        actor: &actor,
    };
    Ok(Json(
        change_scope(&app, &trace, caller, &id, request).await?,
    ))
}

/// `POST /tasks/{id}/move`: change status and stage at the supplied
/// version.
async fn task_move(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
    body: Result<Json<MoveRequest>, JsonRejection>,
) -> Result<Json<MoveResponse>, ApiError> {
    let (project, actor) = task_identity(&app, &headers)?;
    let Json(request) = body?;
    let caller = TaskCaller {
        project: &project.id,
        actor: &actor,
    };
    Ok(Json(transition(&app, &trace, caller, &id, request).await?))
}

/// `POST /tasks/{id}/comment`: append a human-readable history entry.
async fn task_comment(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
    body: Result<Json<CommentRequest>, JsonRejection>,
) -> Result<Json<TaskEvent>, ApiError> {
    let (project, actor) = task_identity(&app, &headers)?;
    let Json(request) = body?;
    let caller = TaskCaller {
        project: &project.id,
        actor: &actor,
    };
    Ok(Json(add_comment(&app, &trace, caller, &id, request).await?))
}

/// `GET /tasks/{id}/events`: the task's history, oldest first.
async fn task_history(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<TaskEvents>, ApiError> {
    let (project, actor) = task_identity(&app, &headers)?;
    Ok(Json(TaskEvents {
        events: history(&app, &project.id, &actor, &id).await?,
    }))
}

/// `POST /tasks/{id}/link`: add or remove a directed link. The repository
/// returns the updated source task, not a view.
async fn task_link(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Extension(trace): Extension<Trace>,
    body: Result<Json<LinkRequest>, JsonRejection>,
) -> Result<Json<Task>, ApiError> {
    let (project, actor) = task_identity(&app, &headers)?;
    let Json(request) = body?;
    let caller = TaskCaller {
        project: &project.id,
        actor: &actor,
    };
    Ok(Json(change_link(&app, &trace, caller, &id, request).await?))
}

/// `POST /tasks/{id}/files`: replace the files the task plans to change
/// with the whole set in the body.
async fn task_set_files(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Result<Json<FilesRequest>, JsonRejection>,
) -> Result<Json<FilesReply>, ApiError> {
    let (project, actor) = task_identity(&app, &headers)?;
    let Json(request) = body?;
    let caller = TaskCaller {
        project: &project.id,
        actor: &actor,
    };
    Ok(Json(replace_files(&app, caller, &id, request.files).await?))
}

/// `GET /tasks/{id}/files`: the files the task plans to change, as stored.
async fn task_files(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<FilesReply>, ApiError> {
    let (project, _) = task_identity(&app, &headers)?;
    Ok(Json(stored_files(&app, &project.id, &id).await?))
}

/// `GET /tasks/conflicts`: the pairs of the caller's open tasks that plan
/// to change the same file; with `?task=<id>`, only the pairs that include
/// that task.
async fn task_conflicts(
    State(app): State<App>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<ConflictsReply>, ApiError> {
    let (project, _) = task_identity(&app, &headers)?;
    let task = conflicts_query(uri.query())?;
    Ok(Json(ConflictsReply {
        conflicts: task_conflicts_of(&app, &project.id, task.as_deref()).await?,
    }))
}

/// Create a task and record what was asked, with its id only on success.
async fn create_task(
    app: &App,
    trace: &Trace,
    caller: TaskCaller<'_>,
    request: NewTask,
) -> Result<Task, ApiError> {
    Ok(trace
        .recorded(
            async {
                check_new_task(caller.actor, &request)?;
                app.ensure_project(caller.project).await?;
                app.tasks
                    .create(caller.project, caller.actor, request.clone())
                    .await
            },
            |result| telemetry::task_created(&request, result),
        )
        .await?)
}

async fn list_tasks(
    app: &App,
    project: &str,
    query: ListQuery,
) -> Result<Vec<Task>, ApiError> {
    check_list(&query)?;
    app.ensure_project(project).await?;
    Ok(app.tasks.list(project, query).await?)
}

async fn get_task(
    app: &App,
    project: &str,
    id: &str,
    fields: Option<&[String]>,
) -> Result<TaskView, ApiError> {
    if let Some(fields) = fields {
        check_fields(fields)?;
    }
    app.ensure_project(project).await?;
    Ok(app.tasks.get(project, id, fields).await?)
}

async fn set_fields(
    app: &App,
    trace: &Trace,
    caller: TaskCaller<'_>,
    id: &str,
    request: SetRequest,
) -> Result<Task, ApiError> {
    Ok(trace
        .recorded(
            async {
                check_set(caller.actor, &request)?;
                app.ensure_project(caller.project).await?;
                app.tasks
                    .update_fields(
                        caller.project,
                        caller.actor,
                        id,
                        request.clone(),
                    )
                    .await
            },
            |result| telemetry::task_set(id, &request, result),
        )
        .await?)
}

async fn approve_task(
    app: &App,
    trace: &Trace,
    caller: TaskCaller<'_>,
    id: &str,
    request: ApproveRequest,
) -> Result<Task, ApiError> {
    Ok(trace
        .recorded(
            async {
                check_approve(caller.actor)?;
                app.ensure_project(caller.project).await?;
                app.tasks
                    .approve(caller.project, caller.actor, id, request.clone())
                    .await
            },
            |result| telemetry::task_approve(id, &request, result),
        )
        .await?)
}

async fn change_scope(
    app: &App,
    trace: &Trace,
    caller: TaskCaller<'_>,
    id: &str,
    request: ScopeRequest,
) -> Result<Task, ApiError> {
    Ok(trace
        .recorded(
            async {
                check_scope_request(caller.actor, &request)?;
                app.ensure_project(caller.project).await?;
                app.tasks
                    .change_scope(caller.project, caller.actor, id, request.clone())
                    .await
            },
            |result| telemetry::task_scope(id, &request, result),
        )
        .await?)
}

/// Read the origin for telemetry, then perform the versioned move. The mutex
/// only carries that origin from the read to the event builder; it keeps the
/// operation future `Send` without making the read a second recorded write.
async fn transition(
    app: &App,
    trace: &Trace,
    caller: TaskCaller<'_>,
    id: &str,
    request: MoveRequest,
) -> Result<MoveResponse, ApiError> {
    let before = std::sync::Mutex::new(None);
    let operation = async {
        check_move(caller.actor, &request)?;
        app.ensure_project(caller.project).await?;
        let view = app.tasks.get(caller.project, id, None).await?;
        *before.lock().unwrap() = Some(task_from_view(view)?);
        app.tasks
            .transition(caller.project, caller.actor, id, request.clone())
            .await
    };
    let task = trace
        .recorded(operation, |result| {
            let before = before.lock().unwrap();
            telemetry::task_transition(id, before.as_ref(), &request, result)
        })
        .await?;
    let from = before
        .lock()
        .unwrap()
        .as_ref()
        .map(|task| position(task.status, task.stage))
        .expect("a successful move read its origin");
    Ok(MoveResponse { task, from })
}

async fn add_comment(
    app: &App,
    trace: &Trace,
    caller: TaskCaller<'_>,
    id: &str,
    request: CommentRequest,
) -> Result<TaskEvent, ApiError> {
    Ok(trace
        .recorded(
            async {
                check_comment(caller.actor, &request)?;
                app.ensure_project(caller.project).await?;
                app.tasks
                    .comment(caller.project, caller.actor, id, request.clone())
                    .await
            },
            |result| telemetry::task_comment(id, &request, result),
        )
        .await?)
}

async fn history(
    app: &App,
    project: &str,
    actor: &str,
    id: &str,
) -> Result<Vec<TaskEvent>, ApiError> {
    check_task_name(actor, "the caller")?;
    app.ensure_project(project).await?;
    Ok(app.tasks.events(project, actor, id).await?)
}

async fn change_link(
    app: &App,
    trace: &Trace,
    caller: TaskCaller<'_>,
    id: &str,
    request: LinkRequest,
) -> Result<Task, ApiError> {
    Ok(trace
        .recorded(
            async {
                check_link_request(&request)?;
                check_task_name(caller.actor, "the caller")?;
                app.ensure_project(caller.project).await?;
                app.tasks
                    .link(caller.project, caller.actor, id, request.clone())
                    .await
            },
            |result| telemetry::task_link(id, &request, result),
        )
        .await?)
}

async fn replace_files(
    app: &App,
    caller: TaskCaller<'_>,
    id: &str,
    files: Vec<String>,
) -> Result<FilesReply, ApiError> {
    check_files(&files)?;
    app.ensure_project(caller.project).await?;
    Ok(app
        .tasks
        .set_files(caller.project, caller.actor, id, files)
        .await?)
}

async fn stored_files(
    app: &App,
    project: &str,
    id: &str,
) -> Result<FilesReply, ApiError> {
    app.ensure_project(project).await?;
    Ok(app.tasks.files(project, id).await?)
}

async fn task_conflicts_of(
    app: &App,
    project: &str,
    task: Option<&str>,
) -> Result<Vec<Conflict>, ApiError> {
    app.ensure_project(project).await?;
    Ok(app.tasks.conflicts(project, task).await?)
}

/// `POST /events/reindex`: rebuild the event table from the JSONL
/// files. Anyone who can reach the user-only socket may ask: the table is
/// a copy of the files, and rebuilding it changes no result.
async fn events_reindex(State(app): State<App>) -> Result<Json<Reindex>, ApiError> {
    Ok(Json(app.events.reindex().await?))
}

async fn not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        code::NOT_FOUND,
        "no such route; the CLI and specdev-server versions may not match",
    )
}

fn header_text(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// The largest body a request may carry: the import's and the files
/// route's are the two exceptions to [`BODY_LIMIT`]. The call-log
/// middleware reads the body before the router does, so it asks here too.
fn body_limit(method: &str, path: &str) -> usize {
    if method != "POST" {
        return BODY_LIMIT;
    }
    // `/tasks/<id>/files`: the id is a short id or a slug, so the path is
    // not compared whole.
    let (before, after) = routes::TASK_FILES
        .split_once("{id}")
        .expect("the files route addresses a task by {id}");
    let files = path
        .strip_prefix(before)
        .and_then(|id| id.strip_suffix(after))
        .is_some_and(|id| !id.is_empty() && !id.contains('/'));
    if path == routes::IMPORT {
        IMPORT_BODY_LIMIT
    } else if files {
        FILES_BODY_LIMIT
    } else {
        BODY_LIMIT
    }
}

/// One tracing line per request: method, path, status, and time; bodies and
/// the root header stay out of it. One `server.request` event goes to the
/// log files (`specdev_api::calllog`) with the request's size, never its
/// body. The trace every event of the request shares rides in the request's
/// extensions, for the mail routes to write through.
async fn log(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let body_limit = body_limit(method.as_str(), &path);
    let logging = calllog::enabled();
    let trace = if logging {
        Trace::start(request.headers())
    } else {
        Trace::silent()
    };
    let mark = trace.mark();

    let (mut request, body_bytes) = if logging {
        let (parts, body) = request.into_parts();
        let Ok(bytes) = axum::body::to_bytes(body, body_limit).await else {
            return ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                code::BAD_REQUEST,
                format!("request body exceeds {body_limit} bytes"),
            )
            .into_response();
        };
        let size = (!bytes.is_empty()).then(|| bytes.len());
        (Request::from_parts(parts, Body::from(bytes)), size)
    } else {
        (request, None)
    };
    request.extensions_mut().insert(trace.clone());

    let mut response = next.run(request).await;
    let status = response.status();
    tracing::info!(
        %method,
        path,
        status = status.as_u16(),
        ms = mark.elapsed(),
        "request"
    );
    if !logging {
        return response;
    }
    // The code of a failure, off the response the client gets unchanged.
    let mut error_code = None;
    if status.is_client_error() || status.is_server_error() {
        let (parts, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, usize::MAX)
            .await
            .unwrap_or_default();
        error_code = serde_json::from_slice::<ErrorBody>(&bytes)
            .ok()
            .map(|ErrorBody { error }| error.code);
        response = Response::from_parts(parts, Body::from(bytes));
    }
    trace.request(
        mark,
        method.as_str(),
        &path,
        status.as_u16(),
        body_bytes,
        error_code.as_deref(),
    );
    response
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;
    use serde_json::json;
    use specdev_api::event::{Kind as TelemetryKind, Outcome};
    use specdev_api::routes::{MessageKind, ThreadStatus};
    use specdev_api::task::{
        ApproveRequest, CommentRequest, EventKind, Kind, LinkKind, LinkRequest,
        ListQuery, MoveRequest, NewTask, Priority, Risk, ScopeRequest, SetRequest,
        Stage, Status, TaskPatch,
    };
    use surrealdb::Surreal;
    use surrealdb::engine::any::Any;

    use super::*;
    use crate::decide::{Decider, MODEL, OpenRouter};
    use crate::events::SurrealEvents;
    use crate::mail::SurrealMail;
    use crate::project::SurrealProjects;
    use crate::task::SurrealTasks;
    use crate::testkit::scenario;
    use crate::worker::Config;

    /// A reader over no files, for routes that need none.
    fn no_events() -> Arc<Reader> {
        Arc::new(Reader::new(
            Arc::new(SurrealEvents::new(Database::unconfigured())),
            std::path::PathBuf::new(),
        ))
    }

    /// A named agent of the test project.
    fn who(name: &'static str) -> Caller<'static> {
        Caller {
            project: "project",
            name,
        }
    }

    /// A trace that writes nowhere, for calls that only look at the result.
    fn quiet() -> Trace {
        Trace::silent()
    }

    /// A request that starts a thread.
    fn prompt(body: &str) -> SendRequest {
        SendRequest {
            to: "coder".into(),
            body: body.into(),
            kind: MessageKind::Prompt,
            thread: None,
            subject: "Unit 2".into(),
            task: None,
            reply_to: None,
        }
    }

    fn task_who(name: &'static str) -> TaskCaller<'static> {
        TaskCaller {
            project: "project",
            actor: name,
        }
    }

    fn task_new(title: &str, label: &str) -> NewTask {
        NewTask {
            title: title.into(),
            slug: title.to_lowercase().replace(' ', "-"),
            kind: Kind::Feature,
            priority: Priority::P2,
            risk: Risk::Safe,
            labels: vec![label.into()],
            parent: None,
            source: None,
            scope: vec!["crates/server".into()],
            body: String::new(),
            goal: String::new(),
            plan: String::new(),
            acceptance: String::new(),
        }
    }

    fn task_query() -> ListQuery {
        ListQuery {
            status: None,
            kind: None,
            priority: None,
            label: None,
            assignee: None,
            updated_since: None,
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

    fn assert_unconfigured(error: ApiError) {
        assert_eq!(
            (error.status, error.code),
            (StatusCode::SERVICE_UNAVAILABLE, code::STORE_UNCONFIGURED)
        );
    }

    async fn app(mail: Arc<dyn MailRepo>) -> App {
        app_with_decider(mail, None).await
    }

    async fn app_with_decider(
        mail: Arc<dyn MailRepo>,
        decider: Option<Arc<dyn Decider>>,
    ) -> App {
        let (inference, _worker) = Inference::spawn(Config {
            capacity: 8,
            deadline: Duration::from_secs(30),
            decider,
        });
        App {
            inference,
            store: Store::default(),
            database: Database::unconfigured(),
            mail,
            projects: Arc::new(SurrealProjects::new(Database::unconfigured())),
            tasks: Arc::new(SurrealTasks::new(Database::unconfigured())),
            ensured_projects: Arc::new(Mutex::new(HashSet::new())),
            events: no_events(),
            started: Instant::now(),
            exe: None,
            shutdown: Arc::new(Notify::new()),
        }
    }

    /// An app whose project, mailbox, and task repositories share a fresh
    /// SurrealDB in memory with all three schemas applied.
    async fn memory_app() -> App {
        memory_app_and_db().await.0
    }

    async fn memory_app_and_db() -> (App, Surreal<Any>) {
        let schema = format!(
            "{}\n{}\n{}",
            crate::testkit::PROJECT_SCHEMA,
            crate::testkit::MAIL_SCHEMA,
            crate::testkit::TASK_SCHEMA
        );
        let db: Surreal<Any> = crate::testkit::memory_db(&schema).await;
        let mut app = app(Arc::new(SurrealMail::on(db.clone()))).await;
        app.database = Database::memory(db.clone());
        app.projects = Arc::new(SurrealProjects::on(db.clone()));
        app.tasks = Arc::new(SurrealTasks::on(db.clone()));
        (app, db)
    }

    #[tokio::test]
    async fn health_reports_decider_configuration_without_a_model_call() {
        for configured in [false, true] {
            let decider = configured.then(|| {
                Arc::new(OpenRouter::new("test-key", Duration::from_secs(1)))
                    as Arc<dyn Decider>
            });
            let app = app_with_decider(
                Arc::new(SurrealMail::new(Database::unconfigured())),
                decider,
            )
            .await;
            let Json(report) = health(State(app)).await;
            assert_eq!(report.decider.model, MODEL);
            assert_eq!(report.decider.configured, configured);
            assert_eq!(report.decider.calls, 0);
            assert_eq!(report.store, routes::StoreHealth::Unconfigured);
            let value = serde_json::to_value(&report).unwrap();
            assert_eq!(value["store"], json!({"state": "unconfigured"}));
            let json = serde_json::to_string(&report).unwrap();
            assert!(!json.contains("test-key"), "{json}");
        }
    }

    #[tokio::test]
    async fn status_includes_the_store_probe() {
        let app = app(Arc::new(SurrealMail::new(Database::unconfigured()))).await;
        let Json(report) = status(State(app), HeaderMap::new()).await;
        assert!(report.store.is_none());
        assert_eq!(report.store_health, Some(routes::StoreHealth::Unconfigured));
        let value = serde_json::to_value(report).unwrap();
        assert_eq!(value["store_health"], json!({"state": "unconfigured"}));
    }

    /// A binary is stale once its file is touched, replaced, or gone, and a
    /// server that recorded nothing is never stale.
    #[test]
    fn a_binary_is_stale_once_its_file_changes_or_goes_away() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("specdev-server");
        std::fs::write(&path, b"old build").unwrap();
        assert!(
            Binary::at(&dir.path().join("missing")).is_none(),
            "nothing recorded: never stale"
        );

        // Touched: the same file with a later modification time.
        let binary = Binary::at(&path).unwrap();
        assert!(!binary.stale());
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(10))
            .unwrap();
        assert!(binary.stale());

        // Replaced with the modification time kept: still a different file.
        let binary = Binary::at(&path).unwrap();
        let fresh = dir.path().join(".incoming");
        std::fs::write(&fresh, b"new build").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&fresh)
            .unwrap()
            .set_modified(binary.stamp.modified)
            .unwrap();
        std::fs::rename(&fresh, &path).unwrap();
        assert!(binary.stale());

        // Gone.
        let binary = Binary::at(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(binary.stale());
    }

    /// `/health` and `/status` carry `stale` once the recorded binary
    /// changed, and leave it out before.
    #[tokio::test]
    async fn health_and_status_say_when_the_binary_changed_since_startup() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("specdev-server");
        std::fs::write(&path, b"build").unwrap();
        let mut app =
            app(Arc::new(SurrealMail::new(Database::unconfigured()))).await;
        assert!(!app.stale(), "no binary recorded");
        app.exe = Binary::at(&path);

        let Json(report) = health(State(app.clone())).await;
        assert!(!report.stale);
        assert!(
            serde_json::to_value(&report)
                .unwrap()
                .get("stale")
                .is_none()
        );

        std::fs::remove_file(&path).unwrap();
        let Json(report) = health(State(app.clone())).await;
        assert!(report.stale);
        assert_eq!(serde_json::to_value(&report).unwrap()["stale"], true);
        let Json(report) = status(State(app), HeaderMap::new()).await;
        assert!(report.stale);
    }

    #[test]
    fn the_agent_header_is_required_and_validated() {
        let mut headers = HeaderMap::new();
        let missing = agent(&headers).unwrap_err();
        assert_eq!(missing.status, StatusCode::BAD_REQUEST);
        assert!(missing.message.contains("--as"));

        headers.insert(
            specdev_api::AGENT_HEADER,
            HeaderValue::from_static("coder-2"),
        );
        assert_eq!(agent(&headers).unwrap(), "coder-2");

        headers
            .insert(specdev_api::AGENT_HEADER, HeaderValue::from_static("Coder"));
        let invalid = agent(&headers).unwrap_err();
        assert_eq!(
            (invalid.status, invalid.code),
            (StatusCode::BAD_REQUEST, code::BAD_REQUEST)
        );
        assert!(invalid.message.contains("[a-z0-9-]"), "{}", invalid.message);
    }

    #[test]
    fn the_task_actor_defaults_to_operator_and_is_validated_when_present() {
        let headers = HeaderMap::new();
        assert_eq!(task_actor(&headers).unwrap(), "operator");

        let mut headers = headers;
        headers.insert(
            specdev_api::AGENT_HEADER,
            HeaderValue::from_static("worker-1"),
        );
        assert_eq!(task_actor(&headers).unwrap(), "worker-1");

        headers.insert(
            specdev_api::AGENT_HEADER,
            HeaderValue::from_static("Worker 1"),
        );
        let error = task_actor(&headers).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::BAD_REQUEST, code::BAD_REQUEST)
        );
    }

    #[test]
    fn task_queries_decode_filters_and_refuse_bad_shapes() {
        let query = list_query(Some(
            "status=in-progress&kind=feature&priority=p1&label=api&assignee=worker%2D1&updated_since=42",
        ))
        .unwrap();
        assert_eq!(query.status, Some(Status::InProgress));
        assert_eq!(query.kind, Some(Kind::Feature));
        assert_eq!(query.priority, Some(Priority::P1));
        assert_eq!(query.label.as_deref(), Some("api"));
        assert_eq!(query.assignee.as_deref(), Some("worker-1"));
        assert_eq!(query.updated_since, Some(42));
        assert_eq!(list_query(None).unwrap(), task_query());
        assert_eq!(list_query(Some("")).unwrap(), task_query());

        for bad in ["status", "status=draft&status=ready", "last=3", "label=%GG"] {
            let error = list_query(Some(bad)).unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::BAD_REQUEST, code::BAD_REQUEST),
                "{bad}"
            );
        }
        for bad in [
            "status=nope",
            "kind=nope",
            "priority=p9",
            "updated_since=no",
        ] {
            let error = list_query(Some(bad)).unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID),
                "{bad}"
            );
        }

        assert_eq!(fields_param(None).unwrap(), None);
        assert_eq!(fields_param(Some("")).unwrap(), None);
        assert_eq!(
            fields_param(Some("fields=id%2Ctitle")).unwrap(),
            Some(vec!["id".to_string(), "title".to_string()])
        );
        for bad in ["fields", "fields=id&fields=title", "other=id"] {
            let error = fields_param(Some(bad)).unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::BAD_REQUEST, code::BAD_REQUEST),
                "{bad}"
            );
        }

        // The conflicts read takes one optional task, an id or a slug.
        assert_eq!(conflicts_query(None).unwrap(), None);
        assert_eq!(conflicts_query(Some("")).unwrap(), None);
        assert_eq!(
            conflicts_query(Some("task=a234")).unwrap(),
            Some("a234".to_string())
        );
        assert_eq!(
            conflicts_query(Some("task=task-ready")).unwrap(),
            Some("task-ready".to_string())
        );
        for bad in ["task", "task=", "task=a234&task=b234", "last=3", "task=%GG"] {
            let error = conflicts_query(Some(bad)).unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::BAD_REQUEST, code::BAD_REQUEST),
                "{bad}"
            );
        }
    }

    /// Only the import and the files route take a body past the common
    /// limit, and only on `POST`.
    #[test]
    fn only_the_import_and_the_files_route_take_a_large_body() {
        for (method, path, limit) in [
            ("POST", "/import", IMPORT_BODY_LIMIT),
            ("POST", "/tasks/a234/files", FILES_BODY_LIMIT),
            ("POST", "/tasks/task-slug/files", FILES_BODY_LIMIT),
            ("GET", "/tasks/a234/files", BODY_LIMIT),
            ("POST", "/tasks/a234/set", BODY_LIMIT),
            ("POST", "/tasks/a234/files/extra", BODY_LIMIT),
            ("POST", "/tasks/files", BODY_LIMIT),
            ("POST", "/import/extra", BODY_LIMIT),
            ("POST", "/export", BODY_LIMIT),
            ("GET", "/tasks/conflicts", BODY_LIMIT),
        ] {
            assert_eq!(body_limit(method, path), limit, "{method} {path}");
        }
        const { assert!(FILES_BODY_LIMIT > BODY_LIMIT) };
    }

    #[test]
    fn task_failures_map_to_statuses_codes_and_the_current_version() {
        for (error, status, expected) in [
            (
                TaskError::NotFound("a234".into()),
                StatusCode::NOT_FOUND,
                code::NOT_FOUND,
            ),
            (
                TaskError::Invalid("x".into()),
                StatusCode::UNPROCESSABLE_ENTITY,
                code::INVALID,
            ),
            (
                TaskError::NotClosed("task a234 is draft".into()),
                StatusCode::UNPROCESSABLE_ENTITY,
                code::INVALID,
            ),
            (
                TaskError::Conflict { current: 7 },
                StatusCode::CONFLICT,
                code::CONFLICT,
            ),
            (
                TaskError::Unconfigured,
                StatusCode::SERVICE_UNAVAILABLE,
                code::STORE_UNCONFIGURED,
            ),
            (
                TaskError::Store("x".into()),
                StatusCode::BAD_GATEWAY,
                code::STORE,
            ),
        ] {
            let api: ApiError = error.into();
            assert_eq!((api.status, api.code), (status, expected));
            if expected == code::CONFLICT {
                assert!(
                    api.message.contains("current version 7"),
                    "{}",
                    api.message
                );
            }
        }
    }

    #[test]
    fn project_routes_list_get_patch_and_allow_another_slug() {
        scenario(async {
            let app = memory_app().await;
            let listed = list_projects(&app, "caller").await.unwrap();
            assert_eq!(listed.projects.len(), 1);
            assert_eq!(listed.projects[0].slug, "caller");
            assert_eq!(listed.projects[0].name, "caller");

            app.projects.ensure("other", "Other").await.unwrap();
            let listed = list_projects(&app, "caller").await.unwrap();
            assert_eq!(
                listed
                    .projects
                    .iter()
                    .map(|project| project.slug.as_str())
                    .collect::<Vec<_>>(),
                ["caller", "other"]
            );
            let other = get_project(&app, "caller", "other").await.unwrap();
            assert_eq!(other.name, "Other");

            let patched = set_project(
                &app,
                "caller",
                "other",
                ProjectPatch {
                    name: Some("Renamed".into()),
                    description: Some("Another checkout's metadata.".into()),
                    status: Some(specdev_api::project::ProjectStatus::Archived),
                    remote: Some(Some("https://example.com/other.git".into())),
                },
            )
            .await
            .unwrap();
            assert_eq!(patched.slug, "other");
            assert_eq!(patched.name, "Renamed");
            assert_eq!(
                patched.status,
                specdev_api::project::ProjectStatus::Archived
            );
            assert_eq!(
                get_project(&app, "caller", "other").await.unwrap(),
                patched
            );

            let missing = get_project(&app, "caller", "missing").await.unwrap_err();
            assert_eq!(
                (missing.status, missing.code),
                (StatusCode::NOT_FOUND, code::NOT_FOUND)
            );
            let invalid = set_project(
                &app,
                "caller",
                "Bad",
                ProjectPatch {
                    name: Some("Bad".into()),
                    ..ProjectPatch::default()
                },
            )
            .await
            .unwrap_err();
            assert_eq!(
                (invalid.status, invalid.code),
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
            );
            let empty =
                set_project(&app, "caller", "other", ProjectPatch::default())
                    .await
                    .unwrap_err();
            assert_eq!(
                (empty.status, empty.code),
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
            );
        });
    }

    #[test]
    fn project_rename_moves_tasks_and_mail_and_maps_its_refusals() {
        scenario(async {
            let app = memory_app().await;
            let counts = |dry_run: bool| ProjectRenamed {
                from: "old".into(),
                to: "new".into(),
                dry_run,
                tasks: 1,
                threads: 1,
                messages: 1,
                cursors: 0,
            };

            // Both slugs and a same-slug rename are refused before the store.
            for (from, to) in [("Bad", "new"), ("old", "Bad"), ("old", "old")] {
                let error =
                    rename_project(&app, from, to, false).await.unwrap_err();
                assert_eq!(
                    (error.status, error.code),
                    (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID),
                    "{from} -> {to}"
                );
            }
            // A missing source is not found, and the route ensures nothing.
            let error = rename_project(&app, "missing", "new", false)
                .await
                .unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::NOT_FOUND, code::NOT_FOUND)
            );
            assert!(app.ensured_projects.lock().await.is_empty());

            // A task and a thread under the old slug.
            let old = TaskCaller {
                project: "old",
                actor: "orch",
            };
            let task =
                create_task(&app, &quiet(), old, task_new("Stored task", "api"))
                    .await
                    .unwrap();
            let sent = send(
                &app,
                &quiet(),
                Caller {
                    project: "old",
                    name: "orch",
                },
                prompt("go"),
            )
            .await
            .unwrap();

            // A dry run counts the move and moves nothing.
            assert_eq!(
                rename_project(&app, "old", "new", true).await.unwrap(),
                counts(true)
            );
            assert_eq!(
                list_tasks(&app, "old", task_query()).await.unwrap().len(),
                1
            );
            assert!(matches!(
                app.projects.get("new").await,
                Err(ProjectError::NotFound(_))
            ));

            // The operator's sequence: a task list in the renamed folder came
            // first and ensured an empty shell under the new slug. The move
            // replaces it with the renamed record.
            assert!(
                list_tasks(&app, "new", task_query())
                    .await
                    .unwrap()
                    .is_empty()
            );
            let shell = app.projects.get("new").await.unwrap();
            assert_eq!(
                (shell.slug.as_str(), shell.description.as_str()),
                ("new", "")
            );
            set_project(
                &app,
                "old",
                "old",
                ProjectPatch {
                    description: Some("Kept.".into()),
                    ..ProjectPatch::default()
                },
            )
            .await
            .unwrap();

            // The real move: the record, the task, the thread, and its address.
            assert_eq!(
                rename_project(&app, "old", "new", false).await.unwrap(),
                counts(false)
            );
            let moved = get_project(&app, "new", "new").await.unwrap();
            assert_eq!(
                (moved.name.as_str(), moved.description.as_str()),
                ("new", "Kept.")
            );
            assert_eq!(
                get_project(&app, "new", "old").await.unwrap_err().status,
                StatusCode::NOT_FOUND
            );
            assert!(
                list_tasks(&app, "old", task_query())
                    .await
                    .unwrap()
                    .is_empty()
            );
            let listed = list_tasks(&app, "new", task_query()).await.unwrap();
            assert_eq!(
                (
                    listed[0].id.as_str(),
                    listed[0].project.as_str(),
                    listed[0].version
                ),
                (task.id.as_str(), "new", task.version)
            );
            assert_eq!(
                get_task(&app, "old", &task.id, None)
                    .await
                    .unwrap_err()
                    .status,
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                get_task(&app, "new", &task.id, None).await.unwrap().task["id"],
                task.id
            );
            // The inbox follows the addresses: coder of the new project has
            // not read the prompt, and nothing is left under the old one.
            assert_eq!(
                poll_inbox(
                    &app,
                    Caller {
                        project: "new",
                        name: "coder",
                    },
                    0
                )
                .await
                .unwrap()
                .threads
                .len(),
                1
            );
            assert!(
                poll_inbox(
                    &app,
                    Caller {
                        project: "old",
                        name: "coder",
                    },
                    0
                )
                .await
                .unwrap()
                .threads
                .is_empty()
            );
            assert_eq!(
                read_thread(
                    &app,
                    &quiet(),
                    Caller {
                        project: "new",
                        name: "orch",
                    },
                    &sent.thread
                )
                .await
                .unwrap()
                .thread
                .participants,
                ["orch@new", "coder@new"]
            );

            // A target in use is a conflict, and nothing moves.
            create_task(
                &app,
                &quiet(),
                TaskCaller {
                    project: "taken",
                    actor: "orch",
                },
                task_new("Taken task", "api"),
            )
            .await
            .unwrap();
            let error = rename_project(&app, "new", "taken", false)
                .await
                .unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::CONFLICT, code::CONFLICT)
            );
            assert!(error.message.contains("taken"), "{}", error.message);
            assert_eq!(get_project(&app, "new", "new").await.unwrap().slug, "new");

            // Without a store the route says so, after the same checks.
            let bare = app_with_decider(
                Arc::new(SurrealMail::new(Database::unconfigured())),
                None,
            )
            .await;
            assert_unconfigured(
                rename_project(&bare, "old", "new", false)
                    .await
                    .unwrap_err(),
            );
            assert_eq!(
                rename_project(&bare, "old", "old", false)
                    .await
                    .unwrap_err()
                    .status,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        });
    }

    /// The caller's export is that project alone, ensured first; `all` is
    /// every stored project and a pure read.
    #[test]
    fn the_callers_export_is_its_project_alone_and_all_is_every_project() {
        scenario(async {
            let (app, _) = memory_app_and_db().await;
            app.projects.ensure("caller", "Caller").await.unwrap();
            app.projects.ensure("other", "Other").await.unwrap();
            app.tasks
                .create("caller", "orch", task_new("Caller task", "api"))
                .await
                .unwrap();
            app.tasks
                .create("other", "orch", task_new("Other task", "api"))
                .await
                .unwrap();

            let scoped = export_scope(&app, "caller").await.unwrap().0;
            assert_eq!(scoped.projects.len(), 1);
            assert_eq!(scoped.projects[0].project.slug, "caller");
            assert_eq!(scoped.projects[0].tasks.len(), 1);
            assert_eq!(scoped.projects[0].tasks[0].task.title, "Caller task");

            let all = export_all(&app).await.unwrap().0;
            assert_eq!(
                all.projects
                    .iter()
                    .map(|project| project.project.slug.as_str())
                    .collect::<Vec<_>>(),
                ["caller", "other"]
            );
        });
    }

    /// `?project=<slug>` reads that one stored project, whichever project
    /// the caller is, and is a pure read: an unknown project is 404 and
    /// stays missing, an invalid slug is refused before the store.
    #[test]
    fn a_named_export_is_that_project_alone_and_creates_nothing() {
        scenario(async {
            let (app, _) = memory_app_and_db().await;
            app.projects.ensure("caller", "Caller").await.unwrap();
            app.projects.ensure("other", "Other").await.unwrap();
            app.tasks
                .create("caller", "orch", task_new("Caller task", "api"))
                .await
                .unwrap();
            app.tasks
                .create("other", "orch", task_new("Other task", "api"))
                .await
                .unwrap();
            let named = export_project(&app, "other").await.unwrap().0;
            let only = named.projects.as_slice();
            assert_eq!(only.len(), 1);
            assert_eq!(only[0].project.slug, "other");
            assert_eq!(only[0].tasks.len(), 1);
            assert_eq!(only[0].tasks[0].task.title, "Other task");

            let error = export_project(&app, "missing").await.unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::NOT_FOUND, code::NOT_FOUND)
            );
            assert!(error.message.contains("missing"), "{}", error.message);
            let stored: Vec<String> = app
                .projects
                .list()
                .await
                .unwrap()
                .into_iter()
                .map(|project| project.slug)
                .collect();
            assert_eq!(
                stored,
                ["caller", "other"],
                "asking for a project must not create it"
            );

            let error = export_project(&app, "Not_Slug").await.unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
            );
        });
    }

    #[test]
    fn export_query_is_closed_and_defaults_to_the_callers_project() {
        assert_eq!(export_query(None).unwrap(), ExportScope::Caller);
        assert_eq!(
            export_query(Some("all=false")).unwrap(),
            ExportScope::Caller
        );
        assert_eq!(export_query(Some("all=true")).unwrap(), ExportScope::All);
        for query in ["project=beta", "project=beta&all=false", "project=be%74a"] {
            assert_eq!(
                export_query(Some(query)).unwrap(),
                ExportScope::Project("beta".into()),
                "{query}"
            );
        }
        for query in [
            "all",
            "all=yes",
            "all=1",
            "all=true&all=false",
            "projects=all",
            "project",
            "project=alpha&project=beta",
        ] {
            let error = export_query(Some(query)).unwrap_err();
            assert_eq!(error.status, StatusCode::BAD_REQUEST, "{query}");
        }
        // Two scopes in one request are refused, not resolved one way.
        let error = export_query(Some("project=beta&all=true")).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
        );
    }

    #[test]
    fn task_and_mail_requests_ensure_their_project_once() {
        scenario(async {
            let app = memory_app().await;
            create_task(
                &app,
                &quiet(),
                task_who("worker-1"),
                task_new("Stored task", "api"),
            )
            .await
            .unwrap();
            send(&app, &quiet(), who("orch"), prompt("go"))
                .await
                .unwrap();
            let project = app.projects.get("project").await.unwrap();
            assert_eq!(project.slug, "project");
            assert_eq!(project.name, "project");
            assert_eq!(app.ensured_projects.lock().await.len(), 1);

            list_tasks(&app, "project", task_query()).await.unwrap();
            poll_inbox(&app, who("coder"), 0).await.unwrap();
            assert_eq!(app.ensured_projects.lock().await.len(), 1);
        });
    }

    /// The files and conflicts operations go through the repository like
    /// the other task operations: a set replaces the task's files and reads
    /// back sorted, what the API refuses is refused before the store, and
    /// the conflicts are the caller's project's pairs, one task's when
    /// asked.
    #[test]
    fn files_and_conflicts_run_through_the_repository() {
        scenario(async {
            let (app, _db) = memory_app_and_db().await;
            let caller = task_who("worker-1");
            let first =
                create_task(&app, &quiet(), caller, task_new("First task", "api"))
                    .await
                    .unwrap();
            let second =
                create_task(&app, &quiet(), caller, task_new("Second task", "cli"))
                    .await
                    .unwrap();

            let reply = replace_files(
                &app,
                caller,
                &first.id,
                vec!["src/b.rs".into(), "src/a.rs".into()],
            )
            .await
            .unwrap();
            assert_eq!(reply.task, first.id);
            assert_eq!(reply.files, ["src/a.rs", "src/b.rs"]);
            let read = stored_files(&app, caller.project, "first-task")
                .await
                .unwrap();
            assert_eq!(read, reply);
            assert_eq!(app.ensured_projects.lock().await.len(), 1);

            // Refused before the store is asked, and nothing changed.
            let invalid = replace_files(
                &app,
                caller,
                &first.id,
                vec!["src/a.rs".into(), "src/a.rs".into()],
            )
            .await
            .unwrap_err();
            assert_eq!(
                (invalid.status, invalid.code),
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
            );
            assert_eq!(
                stored_files(&app, caller.project, &first.id)
                    .await
                    .unwrap()
                    .files,
                ["src/a.rs", "src/b.rs"]
            );
            replace_files(
                &app,
                task_who("worker-2"),
                &second.id,
                vec!["src/c.rs".into(), "src/a.rs".into()],
            )
            .await
            .unwrap();

            let (a, b) = if first.id < second.id {
                (&first.id, &second.id)
            } else {
                (&second.id, &first.id)
            };
            let pair = specdev_api::task::Conflict {
                a: a.clone(),
                b: b.clone(),
                paths: vec!["src/a.rs".into()],
            };
            assert_eq!(
                task_conflicts_of(&app, caller.project, None).await.unwrap(),
                std::slice::from_ref(&pair)
            );
            for task in [first.id.as_str(), "second-task"] {
                assert_eq!(
                    task_conflicts_of(&app, caller.project, Some(task))
                        .await
                        .unwrap(),
                    std::slice::from_ref(&pair),
                    "{task}"
                );
            }
            let error = task_conflicts_of(&app, caller.project, Some("zzzz"))
                .await
                .unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::NOT_FOUND, code::NOT_FOUND)
            );

            // Another project sees none of it.
            assert!(
                task_conflicts_of(&app, "other", None)
                    .await
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(
                [
                    stored_files(&app, "other", &first.id)
                        .await
                        .unwrap_err()
                        .status,
                    task_conflicts_of(&app, "other", Some(&first.id))
                        .await
                        .unwrap_err()
                        .status,
                    replace_files(
                        &app,
                        TaskCaller {
                            project: "other",
                            actor: "orch"
                        },
                        &first.id,
                        vec!["x.rs".into()]
                    )
                    .await
                    .unwrap_err()
                    .status,
                ],
                [StatusCode::NOT_FOUND; 3]
            );
        });
    }

    #[test]
    fn wait_is_whole_seconds_and_the_only_query_parameter() {
        for (query, wait) in [
            (None, 0),
            (Some(""), 0),
            (Some("wait=0"), 0),
            (Some("wait=12"), 12),
        ] {
            assert_eq!(wait_param(query).unwrap(), wait, "{query:?}");
        }
        for bad in [
            "wait",
            "wait=",
            "wait=1s",
            "wait=-1",
            "wait=1.5",
            "last=3",
            "wait=1&x=2",
            "wait=1&wait=2",
        ] {
            let error = wait_param(Some(bad)).unwrap_err();
            assert_eq!(error.status, StatusCode::BAD_REQUEST, "{bad}");
        }
    }

    #[test]
    fn mail_failures_map_to_statuses_and_codes() {
        let unconfigured: ApiError = MailError::Unconfigured.into();
        assert_eq!(
            (unconfigured.status, unconfigured.code),
            (StatusCode::SERVICE_UNAVAILABLE, code::STORE_UNCONFIGURED)
        );
        assert_eq!(unconfigured.message, MailError::Unconfigured.to_string());
        for (error, status, code) in [
            (
                MailError::NotFound("x".into()),
                StatusCode::NOT_FOUND,
                code::NOT_FOUND,
            ),
            (
                MailError::Invalid("x".into()),
                StatusCode::UNPROCESSABLE_ENTITY,
                code::INVALID,
            ),
            (
                MailError::Forbidden("x".into()),
                StatusCode::FORBIDDEN,
                code::FORBIDDEN,
            ),
            (
                MailError::Store("x".into()),
                StatusCode::BAD_GATEWAY,
                code::STORE,
            ),
        ] {
            let api: ApiError = error.into();
            assert_eq!((api.status, api.code), (status, code));
        }
    }

    #[test]
    fn the_task_flow_runs_through_the_repository_and_records_every_write() {
        scenario(async {
            let (app, db) = memory_app_and_db().await;
            let kept = Arc::new(std::sync::Mutex::new(Vec::new()));
            let trace = Trace::captured(
                "worker-1",
                "rabcdef2345",
                Some(specdev_api::event::Project {
                    id: "0123456789abcdef".into(),
                    name: "project".into(),
                }),
                kept.clone(),
            );
            let caller = task_who("worker-1");

            let created = create_task(
                &app,
                &trace,
                caller,
                task_new("Private task title", "api"),
            )
            .await
            .unwrap();
            assert!(specdev_api::task::valid_task_id(&created.id));
            assert_eq!(created.project, "project");
            assert_eq!((created.status, created.version), (Status::Draft, 1));

            let view = get_task(&app, caller.project, &created.id, None)
                .await
                .unwrap();
            assert_eq!(
                view.task,
                serde_json::to_value(&created)
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .clone()
            );
            assert!(view.links.is_empty());

            let other =
                create_task(&app, &trace, caller, task_new("Other task", "cli"))
                    .await
                    .unwrap();
            let listed = list_tasks(
                &app,
                caller.project,
                ListQuery {
                    label: Some("api".into()),
                    ..task_query()
                },
            )
            .await
            .unwrap();
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0], created);

            let patch = TaskPatch {
                title: Some("Renamed".into()),
                labels: Some(vec!["api".into(), "server".into()]),
                assignee: Some("worker-2".into()),
                ..empty_patch()
            };
            let set = set_fields(
                &app,
                &trace,
                caller,
                &created.id,
                SetRequest {
                    intent: None,
                    version: created.version,
                    patch: patch.clone(),
                },
            )
            .await
            .unwrap();
            assert_eq!(set.version, 2);
            assert_eq!(set.title, "Renamed");
            assert_eq!(set.labels, ["api", "server"]);
            assert_eq!(set.assignee.as_deref(), Some("worker-2"));

            let stale = set_fields(
                &app,
                &trace,
                caller,
                &created.id,
                SetRequest {
                    intent: None,
                    version: created.version,
                    patch,
                },
            )
            .await
            .unwrap_err();
            assert_eq!(
                (stale.status, stale.code),
                (StatusCode::CONFLICT, code::CONFLICT)
            );
            assert!(
                stale.message.contains("current version 2"),
                "{}",
                stale.message
            );

            db.query("UPDATE task SET approved = true WHERE short = $short")
                .bind(json!({"short": created.id}))
                .await
                .unwrap()
                .check()
                .unwrap();
            let ready = transition(
                &app,
                &trace,
                caller,
                &created.id,
                MoveRequest {
                    version: set.version,
                    status: Status::Ready,
                    stage: None,
                    reason: None,
                    max_attempts: None,
                    baseline: None,
                    max_in_progress: None,
                    overlap_reason: None,
                },
            )
            .await
            .unwrap();
            assert_eq!(ready.from, "draft");
            let moved = transition(
                &app,
                &trace,
                caller,
                &created.id,
                MoveRequest {
                    version: ready.version,
                    status: Status::InProgress,
                    stage: Some(Stage::Implement),
                    reason: None,
                    max_attempts: None,
                    baseline: Some(vec!["dirty.rs".into()]),
                    max_in_progress: None,
                    overlap_reason: None,
                },
            )
            .await
            .unwrap();
            assert_eq!(moved.from, "ready");
            assert_eq!(moved.version, 4);
            assert_eq!(moved.status, Status::InProgress);
            assert_eq!(moved.stage, Some(Stage::Implement));
            assert_eq!(moved.baseline, ["dirty.rs"]);
            let response = serde_json::to_value(&moved).unwrap();
            assert_eq!(response["from"], "ready");
            assert_eq!(response["id"], created.id);

            let comment = add_comment(
                &app,
                &trace,
                caller,
                &created.id,
                CommentRequest {
                    kind: EventKind::Report,
                    body: "a private report".into(),
                },
            )
            .await
            .unwrap();
            assert_eq!(comment.task, created.id);
            assert_eq!(comment.kind, EventKind::Report);
            let after_comment = get_task(&app, caller.project, &created.id, None)
                .await
                .unwrap();
            assert_eq!(after_comment.task["version"], 4);

            let events = history(&app, caller.project, caller.actor, &created.id)
                .await
                .unwrap();
            let kinds: Vec<EventKind> =
                events.iter().map(|event| event.kind).collect();
            assert_eq!(
                kinds,
                [
                    EventKind::Created,
                    EventKind::Set,
                    EventKind::Transition,
                    EventKind::Transition,
                    EventKind::Report,
                ]
            );
            assert_eq!(events[4].body, "a private report");

            let linked = change_link(
                &app,
                &trace,
                caller,
                &created.id,
                LinkRequest {
                    version: moved.version,
                    to: other.id.clone(),
                    kind: LinkKind::Relates,
                    remove: false,
                },
            )
            .await
            .unwrap();
            assert_eq!(linked.version, 5);
            let linked_view = get_task(&app, caller.project, &created.id, None)
                .await
                .unwrap();
            assert_eq!(
                linked_view.links,
                [specdev_api::task::Link {
                    from: created.id.clone(),
                    to: other.id,
                    kind: LinkKind::Relates,
                }]
            );

            let fields = vec!["id".to_string(), "title".to_string()];
            let projected =
                get_task(&app, caller.project, &created.id, Some(&fields))
                    .await
                    .unwrap();
            assert_eq!(
                projected.task,
                json!({"id": created.id, "title": "Renamed"})
                    .as_object()
                    .unwrap()
                    .clone()
            );
            assert_eq!(projected.links, linked_view.links);
            let invalid = get_task(
                &app,
                caller.project,
                &created.id,
                Some(&["short".into()]),
            )
            .await
            .unwrap_err();
            assert_eq!(
                (invalid.status, invalid.code),
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
            );

            let events = kept.lock().unwrap();
            let endings: Vec<_> = events
                .iter()
                .map(|event| {
                    (event.kind, event.outcome, event.error_code.as_deref())
                })
                .collect();
            assert_eq!(
                endings,
                [
                    (TelemetryKind::TaskCreate, Outcome::Ok, None),
                    (TelemetryKind::TaskCreate, Outcome::Ok, None),
                    (TelemetryKind::TaskSet, Outcome::Ok, None),
                    (
                        TelemetryKind::TaskSet,
                        Outcome::Refused,
                        Some(code::CONFLICT)
                    ),
                    (TelemetryKind::TaskTransition, Outcome::Ok, None),
                    (TelemetryKind::TaskTransition, Outcome::Ok, None),
                    (TelemetryKind::TaskComment, Outcome::Ok, None),
                    (TelemetryKind::TaskLink, Outcome::Ok, None),
                ]
            );
            for event in events.iter() {
                assert_eq!(
                    (event.actor.as_str(), event.request.as_str()),
                    ("worker-1", "rabcdef2345")
                );
                assert_eq!(
                    serde_json::to_value(&event.project).unwrap(),
                    json!({"id": "0123456789abcdef", "name": "project"})
                );
                let line = serde_json::to_string(event).unwrap();
                assert!(
                    !line.contains("Private task title")
                        && !line.contains("a private report"),
                    "{line}"
                );
            }
        });
    }

    #[test]
    fn approve_scope_and_done_handlers_return_tasks_and_record_the_human_steps() {
        scenario(async {
            let (app, db) = memory_app_and_db().await;
            let caller = task_who("worker-1");
            let created =
                create_task(&app, &quiet(), caller, task_new("Human steps", "api"))
                    .await
                    .unwrap();
            let approved = approve_task(
                &app,
                &quiet(),
                caller,
                &created.id,
                ApproveRequest {
                    version: created.version,
                },
            )
            .await
            .unwrap();
            assert_eq!(approved.version, 2);
            assert!(approved.approved);
            let stale = approve_task(
                &app,
                &quiet(),
                caller,
                &created.id,
                ApproveRequest {
                    version: created.version,
                },
            )
            .await
            .unwrap_err();
            assert_eq!(
                (stale.status, stale.code),
                (StatusCode::CONFLICT, code::CONFLICT)
            );

            let scoped = change_scope(
                &app,
                &quiet(),
                caller,
                &created.id,
                ScopeRequest {
                    version: approved.version,
                    add: vec!["crates/api".into(), "crates/api".into()],
                    remove: vec!["crates/server".into()],
                    reason: "the contract is shared".into(),
                },
            )
            .await
            .unwrap();
            assert_eq!(scoped.version, 3);
            assert_eq!(scoped.scope, ["crates/api"]);
            assert!(scoped.approved_scope.is_empty());
            let invalid_scope = change_scope(
                &app,
                &quiet(),
                caller,
                &created.id,
                ScopeRequest {
                    version: scoped.version,
                    add: vec!["../outside".into()],
                    remove: Vec::new(),
                    reason: "not project-relative".into(),
                },
            )
            .await
            .unwrap_err();
            assert_eq!(
                (invalid_scope.status, invalid_scope.code),
                (StatusCode::UNPROCESSABLE_ENTITY, code::INVALID)
            );

            db.query(
                "UPDATE task SET status = 'approval', stage = NONE \
                 WHERE project = $project AND short = $short",
            )
            .bind(json!({"project": caller.project, "short": created.id}))
            .await
            .unwrap()
            .check()
            .unwrap();
            let done = transition(
                &app,
                &quiet(),
                caller,
                &created.id,
                MoveRequest {
                    version: scoped.version,
                    status: Status::Done,
                    stage: None,
                    reason: None,
                    max_attempts: None,
                    baseline: None,
                    max_in_progress: None,
                    overlap_reason: None,
                },
            )
            .await
            .unwrap();
            assert_eq!(done.status, Status::Done);
            assert_eq!(done.version, 4);
            assert_eq!(done.from, "approval");
            let events = history(&app, caller.project, caller.actor, &created.id)
                .await
                .unwrap();
            assert_eq!(
                events.iter().map(|event| event.kind).collect::<Vec<_>>(),
                [
                    EventKind::Created,
                    EventKind::DraftApproved,
                    EventKind::Scope,
                    EventKind::Accepted,
                ]
            );
            assert!(events[1].body.is_empty());
            assert_eq!(events[2].body, "the contract is shared");
            assert_eq!(
                events[2].data,
                json!({"add": ["crates/api", "crates/api"], "remove": ["crates/server"]})
            );
            assert!(events[3].body.is_empty());
            assert_eq!(events[3].data, json!({"from": "approval"}));
        });
    }

    #[test]
    fn without_a_store_every_task_route_says_so_and_writes_record_errors() {
        scenario(async {
            let app =
                app(Arc::new(SurrealMail::new(Database::unconfigured()))).await;
            let kept = Arc::new(std::sync::Mutex::new(Vec::new()));
            let trace =
                Trace::captured("worker-1", "rabcdef2345", None, kept.clone());
            let caller = task_who("worker-1");

            assert_unconfigured(
                get_task(&app, caller.project, "a234", None)
                    .await
                    .unwrap_err(),
            );
            assert_unconfigured(
                list_tasks(&app, caller.project, task_query())
                    .await
                    .unwrap_err(),
            );
            assert_unconfigured(
                history(&app, caller.project, caller.actor, "a234")
                    .await
                    .unwrap_err(),
            );

            assert_unconfigured(
                create_task(
                    &app,
                    &trace,
                    caller,
                    task_new("Private task title", "api"),
                )
                .await
                .unwrap_err(),
            );
            assert_unconfigured(
                set_fields(
                    &app,
                    &trace,
                    caller,
                    "a234",
                    SetRequest {
                        intent: None,
                        version: 1,
                        patch: TaskPatch {
                            title: Some("Renamed".into()),
                            ..empty_patch()
                        },
                    },
                )
                .await
                .unwrap_err(),
            );
            assert_unconfigured(
                approve_task(
                    &app,
                    &trace,
                    caller,
                    "a234",
                    ApproveRequest { version: 1 },
                )
                .await
                .unwrap_err(),
            );
            assert_unconfigured(
                change_scope(
                    &app,
                    &trace,
                    caller,
                    "a234",
                    ScopeRequest {
                        version: 1,
                        add: vec!["src".into()],
                        remove: Vec::new(),
                        reason: "a new boundary".into(),
                    },
                )
                .await
                .unwrap_err(),
            );
            assert_unconfigured(
                transition(
                    &app,
                    &trace,
                    caller,
                    "a234",
                    MoveRequest {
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
                .await
                .unwrap_err(),
            );
            assert_unconfigured(
                add_comment(
                    &app,
                    &trace,
                    caller,
                    "a234",
                    CommentRequest {
                        kind: EventKind::Report,
                        body: "a private report".into(),
                    },
                )
                .await
                .unwrap_err(),
            );
            assert_unconfigured(
                change_link(
                    &app,
                    &trace,
                    caller,
                    "a234",
                    LinkRequest {
                        version: 1,
                        to: "b234".into(),
                        kind: LinkKind::Relates,
                        remove: false,
                    },
                )
                .await
                .unwrap_err(),
            );
            assert_unconfigured(
                replace_files(&app, caller, "a234", vec!["src/lib.rs".into()])
                    .await
                    .unwrap_err(),
            );
            assert_unconfigured(
                stored_files(&app, caller.project, "a234")
                    .await
                    .unwrap_err(),
            );
            assert_unconfigured(
                task_conflicts_of(&app, caller.project, None)
                    .await
                    .unwrap_err(),
            );

            let events = kept.lock().unwrap();
            let kinds: Vec<TelemetryKind> =
                events.iter().map(|event| event.kind).collect();
            assert_eq!(
                kinds,
                [
                    TelemetryKind::TaskCreate,
                    TelemetryKind::TaskSet,
                    TelemetryKind::TaskApprove,
                    TelemetryKind::TaskScope,
                    TelemetryKind::TaskTransition,
                    TelemetryKind::TaskComment,
                    TelemetryKind::TaskLink,
                ]
            );
            for event in events.iter() {
                assert_eq!(event.outcome, Outcome::Error);
                assert_eq!(
                    event.error_code.as_deref(),
                    Some(code::STORE_UNCONFIGURED)
                );
                let line = serde_json::to_string(event).unwrap();
                assert!(
                    !line.contains("Private task title")
                        && !line.contains("a private report"),
                    "{line}"
                );
            }
        });
    }

    #[test]
    fn the_mail_flow_runs_through_the_repository() {
        scenario(async {
            let app = memory_app().await;
            let sent = send(&app, &quiet(), who("orch"), prompt("go"))
                .await
                .unwrap();
            assert_eq!((sent.id.len(), sent.thread.len()), (6, 6));
            assert_eq!(
                (sent.id.as_bytes()[0], sent.thread.as_bytes()[0]),
                (b'm', b't')
            );

            // A reply into the thread, to its sender.
            let reply = send(
                &app,
                &quiet(),
                who("coder"),
                SendRequest {
                    to: "orch".into(),
                    body: "done".into(),
                    kind: MessageKind::Report,
                    thread: Some(sent.thread.clone()),
                    subject: String::new(),
                    task: None,
                    reply_to: Some(sent.id.clone()),
                },
            )
            .await
            .unwrap();
            assert_eq!(reply.thread, sent.thread);

            // A message into a thread takes no subject or task.
            let error = send(
                &app,
                &quiet(),
                who("coder"),
                SendRequest {
                    thread: Some(sent.thread.clone()),
                    subject: "again".into(),
                    ..prompt("x")
                },
            )
            .await
            .unwrap_err();
            assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);

            // The read-only watch routes see the thread and leave the inbox
            // alone, for any caller of the project.
            let listed =
                all_threads(&app, &quiet(), who("operator")).await.unwrap();
            assert_eq!(listed.threads.len(), 1);
            assert_eq!(listed.threads[0].count, 2);
            assert_eq!(listed.threads[0].id, sent.thread);
            let detail =
                thread_detail(&app, &quiet(), who("operator"), &sent.thread)
                    .await
                    .unwrap();
            assert_eq!(detail.messages.len(), 2);
            assert_eq!(detail.thread.subject, "Unit 2");
            assert_eq!(detail.messages[1].id, reply.id, "messages oldest first");

            // The inbox counts; `show` marks one message.
            assert_eq!(
                poll_inbox(&app, who("coder"), 0)
                    .await
                    .unwrap()
                    .threads
                    .len(),
                1
            );
            assert_eq!(
                poll_inbox(&app, who("orch"), 0)
                    .await
                    .unwrap()
                    .threads
                    .len(),
                1
            );
            let shown = show(&app, &quiet(), who("coder"), &sent.id).await.unwrap();
            assert_eq!((shown.count, shown.thread.subject.as_str()), (2, "Unit 2"));
            assert_eq!(shown.message.id, sent.id);
            let inbox = poll_inbox(&app, who("coder"), 0).await.unwrap();
            assert!(inbox.threads.is_empty(), "the only message was orch's");

            // Reading a thread moves its cursor.
            let view = read_thread(&app, &quiet(), who("orch"), &sent.thread)
                .await
                .unwrap();
            assert_eq!(view.unseen, [reply.id.as_str()]);
            assert!(
                poll_inbox(&app, who("orch"), 0)
                    .await
                    .unwrap()
                    .threads
                    .is_empty()
            );

            // Rights: hidden, then forbidden, then closed.
            assert_eq!(
                show(&app, &quiet(), who("stranger"), &sent.id)
                    .await
                    .unwrap_err()
                    .status,
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                read_thread(&app, &quiet(), who("stranger"), &sent.thread)
                    .await
                    .unwrap_err()
                    .status,
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                close_thread(&app, &quiet(), who("coder"), &sent.thread)
                    .await
                    .unwrap_err()
                    .status,
                StatusCode::FORBIDDEN
            );
            let closed = close_thread(&app, &quiet(), who("orch"), &sent.thread)
                .await
                .unwrap();
            assert_eq!(closed.status, ThreadStatus::Closed);
            assert_eq!(closed.participants, ["orch@project", "coder@project"]);
        });
    }

    #[test]
    fn the_inbox_poll_waits_for_mail_and_ends_on_shutdown() {
        scenario(async {
            let app = Arc::new(memory_app().await);

            // Nothing new: the poll runs out after its wait, not before.
            let started = Instant::now();
            let inbox = poll_inbox(&app, who("orch"), 1).await.unwrap();
            assert!(inbox.threads.is_empty());
            let waited = started.elapsed();
            assert!(waited >= Duration::from_secs(1), "gave up after {waited:?}");

            // Mail that lands during the wait ends it early.
            let started = Instant::now();
            let app_for_poll = app.clone();
            let poll = tokio::spawn(async move {
                poll_inbox(&app_for_poll, who("coder"), 30).await.unwrap()
            });
            tokio::time::sleep(Duration::from_millis(1_300)).await;
            assert!(!poll.is_finished(), "nothing new yet");
            send(&app, &quiet(), who("orch"), prompt("wake up"))
                .await
                .unwrap();
            let inbox = poll.await.unwrap();
            let waited = started.elapsed();
            assert_eq!(inbox.threads.len(), 1);
            assert!(waited < Duration::from_secs(5), "polled for {waited:?}");

            // A shutdown ends a long poll at once.
            let app_for_poll = app.clone();
            let poll = tokio::spawn(async move {
                poll_inbox(&app_for_poll, who("orch"), 3_600).await.unwrap()
            });
            tokio::time::sleep(Duration::from_millis(100)).await;
            let started = Instant::now();
            app.shutdown.notify_one();
            let inbox = poll.await.unwrap();
            assert!(inbox.threads.is_empty());
            assert!(started.elapsed() < Duration::from_secs(1));
        });
    }

    #[test]
    fn every_mail_operation_leaves_one_event_with_what_was_asked() {
        use specdev_api::event::{Kind, Outcome};
        scenario(async {
            let app = memory_app().await;
            let kept = Arc::new(std::sync::Mutex::new(Vec::new()));
            let trace = |actor: &str| {
                Trace::captured(
                    actor,
                    "rabcdef2345",
                    Some(specdev_api::event::Project {
                        id: "0123456789abcdef".into(),
                        name: "project".into(),
                    }),
                    kept.clone(),
                )
            };
            // A message into `thread`.
            let into = |thread: &str, to: &str, body: &str, kind: MessageKind| {
                SendRequest {
                    to: to.into(),
                    body: body.into(),
                    kind,
                    thread: Some(thread.into()),
                    subject: String::new(),
                    task: None,
                    reply_to: None,
                }
            };

            let sent = send(
                &app,
                &trace("orch"),
                who("orch"),
                prompt("implement unit 2"),
            )
            .await
            .unwrap();
            let shown = show(&app, &trace("coder"), who("coder"), &sent.id)
                .await
                .unwrap();
            let reply = send(
                &app,
                &trace("coder"),
                who("coder"),
                SendRequest {
                    reply_to: Some(sent.id.clone()),
                    ..into(&sent.thread, "orch", "done", MessageKind::Report)
                },
            )
            .await
            .unwrap();
            let question = send(
                &app,
                &trace("coder"),
                who("coder"),
                into(
                    &sent.thread,
                    "tester",
                    "which tests?",
                    MessageKind::Question,
                ),
            )
            .await
            .unwrap();
            let read = read_thread(&app, &trace("orch"), who("orch"), &sent.thread)
                .await
                .unwrap();
            let listed =
                all_threads(&app, &trace("tui"), who("tui")).await.unwrap();
            assert_eq!(listed.threads.len(), 1);
            let browsed =
                thread_detail(&app, &trace("tui"), who("tui"), &sent.thread)
                    .await
                    .unwrap();
            assert_eq!(browsed.messages.len(), 3);
            close_thread(&app, &trace("orch"), who("orch"), &sent.thread)
                .await
                .unwrap();

            // Refused: a participant may not close; text that is no id is
            // no thread; a body over the cap is counted, not kept.
            close_thread(&app, &trace("coder"), who("coder"), &sent.thread)
                .await
                .unwrap_err();
            send(
                &app,
                &trace("orch"),
                who("orch"),
                into("a private thread", "coder", "x", MessageKind::Note),
            )
            .await
            .unwrap_err();
            let mut long = prompt(&"é".repeat(2_001));
            long.subject = "a private subject".into();
            send(&app, &trace("orch"), who("orch"), long)
                .await
                .unwrap_err();

            // One event per operation, in order: what was asked, then how
            // it ended.
            let thread = sent.thread.as_str();
            let last = read.messages.last().map(|message| message.created).unwrap();
            let expected = vec![
                (
                    Kind::MailCreateThread,
                    format!(
                        "orch creates {thread} with {} for coder (prompt, 16 chars)",
                        sent.id
                    ),
                    serde_json::json!({
                        "thread": thread, "message": sent.id, "kind": "prompt",
                        "body_chars": 16, "to": "coder", "subject_chars": 6,
                    }),
                ),
                (
                    Kind::MailMarkSeen,
                    format!(
                        "coder marks {thread} seen up to {}",
                        shown.message.created
                    ),
                    serde_json::json!({"thread": thread, "through": shown.message.created}),
                ),
                (
                    Kind::MailPost,
                    format!(
                        "coder posts {} for orch in {thread} (report, 4 chars) answering {}",
                        reply.id, sent.id
                    ),
                    serde_json::json!({
                        "thread": thread, "message": reply.id, "kind": "report",
                        "body_chars": 4, "to": "orch", "reply_to": sent.id, "added": [],
                    }),
                ),
                (
                    Kind::MailPost,
                    format!(
                        "coder posts {} for tester in {thread} (question, 12 chars); adds tester@project",
                        question.id
                    ),
                    serde_json::json!({
                        "thread": thread, "message": question.id, "kind": "question",
                        "body_chars": 12, "to": "tester", "added": ["tester@project"],
                    }),
                ),
                (
                    Kind::MailMarkSeen,
                    format!("orch marks {thread} seen up to {last}"),
                    serde_json::json!({"thread": thread, "through": last}),
                ),
                (
                    Kind::MailListThreads,
                    "tui lists 1 thread".into(),
                    serde_json::json!({"threads": 1}),
                ),
                (
                    Kind::MailReadThread,
                    format!("tui reads {thread} (3 messages)"),
                    serde_json::json!({"thread": thread, "messages": 3}),
                ),
                (
                    Kind::MailClose,
                    format!("orch closes {thread}"),
                    serde_json::json!({"thread": thread}),
                ),
                (
                    Kind::MailClose,
                    format!("coder closes {thread} → forbidden"),
                    serde_json::json!({"thread": thread}),
                ),
                (
                    Kind::MailPost,
                    "orch posts a message for coder (note, 1 char) → not_found".into(),
                    serde_json::json!({
                        "thread": "", "message": "", "kind": "note",
                        "body_chars": 1, "to": "coder", "added": [],
                    }),
                ),
                (
                    Kind::MailCreateThread,
                    "orch creates a thread for coder (prompt, 2001 chars) → invalid_request"
                        .into(),
                    serde_json::json!({
                        "thread": "", "message": "", "kind": "prompt",
                        "body_chars": 2001, "to": "coder", "subject_chars": 17,
                    }),
                ),
            ];
            let events = kept.lock().unwrap();
            let actual: Vec<(Kind, String, serde_json::Value)> = events
                .iter()
                .map(|event| {
                    (
                        event.kind,
                        event.summary.clone(),
                        serde_json::to_value(&event.data).unwrap(),
                    )
                })
                .collect();
            assert_eq!(actual, expected);

            let endings: Vec<(Outcome, Option<String>, String)> = events
                .iter()
                .map(|event| {
                    (event.outcome, event.error_code.clone(), event.actor.clone())
                })
                .collect();
            assert_eq!(
                endings,
                [
                    (Outcome::Ok, None, "orch".into()),
                    (Outcome::Ok, None, "coder".into()),
                    (Outcome::Ok, None, "coder".into()),
                    (Outcome::Ok, None, "coder".into()),
                    (Outcome::Ok, None, "orch".into()),
                    (Outcome::Ok, None, "tui".into()),
                    (Outcome::Ok, None, "tui".into()),
                    (Outcome::Ok, None, "orch".into()),
                    (Outcome::Refused, Some("forbidden".into()), "coder".into()),
                    (Outcome::Refused, Some("not_found".into()), "orch".into()),
                    (
                        Outcome::Refused,
                        Some("invalid_request".into()),
                        "orch".into()
                    ),
                ]
            );
            let project =
                serde_json::json!({"id": "0123456789abcdef", "name": "project"});
            for event in events.iter() {
                assert_eq!(
                    (event.request.as_str(), event.session.as_str()),
                    ("rabcdef2345", event.actor.as_str())
                );
                assert_eq!(serde_json::to_value(&event.project).unwrap(), project);
                // No body, subject, or text that was no id reaches a line.
                let line = serde_json::to_string(event).unwrap();
                assert!(
                    !line.contains("a private") && !line.contains("implement unit"),
                    "{line}"
                );
            }
        });
    }

    #[test]
    fn without_a_store_every_mail_route_says_so() {
        scenario(async {
            let app =
                app(Arc::new(SurrealMail::new(Database::unconfigured()))).await;
            let unconfigured = StatusCode::SERVICE_UNAVAILABLE;
            assert_eq!(
                send(&app, &quiet(), who("orch"), prompt("go"))
                    .await
                    .unwrap_err()
                    .status,
                unconfigured
            );
            assert_eq!(
                show(&app, &quiet(), who("orch"), "mabcde")
                    .await
                    .unwrap_err()
                    .status,
                unconfigured
            );
            assert_eq!(
                read_thread(&app, &quiet(), who("orch"), "tabcde")
                    .await
                    .unwrap_err()
                    .status,
                unconfigured
            );
            assert_eq!(
                poll_inbox(&app, who("orch"), 0).await.unwrap_err().status,
                unconfigured
            );
            assert_eq!(
                close_thread(&app, &quiet(), who("orch"), "tabcde")
                    .await
                    .unwrap_err()
                    .status,
                unconfigured
            );
            assert_eq!(
                all_threads(&app, &quiet(), who("orch"))
                    .await
                    .unwrap_err()
                    .status,
                unconfigured
            );
            assert_eq!(
                thread_detail(&app, &quiet(), who("orch"), "tabcde")
                    .await
                    .unwrap_err()
                    .status,
                unconfigured
            );
            assert_eq!(
                send(&app, &quiet(), who("orch"), prompt("go"))
                    .await
                    .unwrap_err()
                    .code,
                code::STORE_UNCONFIGURED
            );
        });
    }

    #[test]
    fn events_failures_map_to_statuses_and_codes() {
        let unconfigured: ApiError = EventError::Unconfigured.into();
        assert_eq!(
            (unconfigured.status, unconfigured.code),
            (StatusCode::SERVICE_UNAVAILABLE, code::STORE_UNCONFIGURED)
        );
        assert_eq!(unconfigured.message, EventError::Unconfigured.to_string());
        for (error, status, expected) in [
            (
                EventError::Store("x".into()),
                StatusCode::BAD_GATEWAY,
                code::STORE,
            ),
            (
                EventError::Read {
                    path: "/logs/calls-2026-11.jsonl".into(),
                    source: std::io::Error::other("denied"),
                },
                StatusCode::INTERNAL_SERVER_ERROR,
                code::INTERNAL,
            ),
        ] {
            let api: ApiError = error.into();
            assert_eq!((api.status, api.code), (status, expected));
        }
    }

    /// The body the CLI's `events reindex` parses (`src/events.rs`).
    #[test]
    fn a_rebuild_is_reported_in_the_wire_shape_the_cli_reads() {
        let report = Reindex {
            files: 2,
            events: 3,
            skipped: 1944,
            failed: 0,
            ms: 340,
        };
        assert_eq!(
            serde_json::to_value(report).unwrap(),
            serde_json::json!({
                "files": 2, "events": 3, "skipped": 1944, "failed": 0, "ms": 340
            })
        );
    }

    #[test]
    fn reindex_without_a_store_says_so() {
        scenario(async {
            let app =
                app(Arc::new(SurrealMail::new(Database::unconfigured()))).await;
            let error = events_reindex(State(app)).await.unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::SERVICE_UNAVAILABLE, code::STORE_UNCONFIGURED)
            );
        });
    }

    #[test]
    fn reindex_rebuilds_the_table_from_the_files_through_the_route() {
        scenario(async {
            let db = crate::testkit::memory_db(crate::testkit::EVENT_SCHEMA).await;
            let dir = tempfile::TempDir::new().unwrap();
            let event =
                |id: &str| format!(r#"{{"id":"{id}","v":1,"kind":"cli.call"}}"#);
            std::fs::write(
                dir.path().join("calls-2026-11.jsonl"),
                format!("{}\nnot an event\n{}\n", event("1"), event("2")),
            )
            .unwrap();
            let mut app = app(Arc::new(SurrealMail::on(db.clone()))).await;
            app.events = Arc::new(Reader::new(
                Arc::new(SurrealEvents::on(db.clone())),
                dir.path(),
            ));

            let counts = |report: &Reindex| {
                (report.files, report.events, report.skipped, report.failed)
            };
            let Json(report) = events_reindex(State(app.clone())).await.unwrap();
            assert_eq!(counts(&report), (1, 2, 1, 0));
            // A rebuild starts from the files, so a stale record goes.
            db.query("CREATE event:stale SET v = 1")
                .await
                .unwrap()
                .check()
                .unwrap();
            let Json(report) = events_reindex(State(app)).await.unwrap();
            assert_eq!(counts(&report), (1, 2, 1, 0));
            let mut response = db
                .query("SELECT count() FROM event GROUP ALL")
                .await
                .unwrap()
                .check()
                .unwrap();
            let rows: Vec<serde_json::Value> = response.take(0).unwrap();
            assert_eq!(rows[0]["count"], 2);
        });
    }
}

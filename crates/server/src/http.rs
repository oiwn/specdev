//! The `/v1` routes. Every error is an HTTP status plus
//! `{"error": {"code", "message"}}` (see `specdev_api::v1::code`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use specdev_api::calllog;
use specdev_api::trust::{self, IdentityError, Project};
use specdev_api::v1::{
    self, CloseRequest, DecideRequest, ErrorBody, ErrorDetail, Inbox, MessageView,
    SendRequest, Sent, ThreadView, code,
};
use tokio::sync::Notify;

use crate::code::CodeError;
use crate::database::Database;
use crate::decide::DecideError;
use crate::mail::{Caller, MailError, MailRepo, NewThread, Post};
use crate::store::Store;
use crate::worker::Inference;

/// Request bodies above this are refused before parsing.
const BODY_LIMIT: usize = 65_536;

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
    pub started: Instant,
    /// Notified by `POST /v1/shutdown`; `serve` waits on it.
    pub shutdown: Arc<Notify>,
}

pub fn router(app: App) -> Router {
    Router::new()
        .route(v1::STATUS, get(status))
        .route(v1::HEALTH, get(health))
        .route(v1::PROJECT, get(project))
        .route(v1::PROJECT_RESET, post(reset))
        .route(v1::DECIDE, post(decide))
        .route(v1::CODE_STATS, post(code_stats))
        .route(v1::MAIL_SEND, post(mail_send))
        .route(v1::MAIL_MESSAGE, get(mail_message))
        .route(v1::MAIL_THREAD, get(mail_thread))
        .route(v1::MAIL_INBOX, get(mail_inbox))
        .route(v1::MAIL_CLOSE, post(mail_close))
        .route(v1::SHUTDOWN, post(shutdown))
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
            IdentityError::NotTrusted { .. } | IdentityError::NotGit(_) => {
                (StatusCode::FORBIDDEN, code::UNTRUSTED)
            }
            IdentityError::TrustFile(_) => {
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

impl From<MailError> for ApiError {
    fn from(error: MailError) -> Self {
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
    if !v1::valid_agent(&name) {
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

/// The inbox's `wait` query parameter, in whole seconds: `?wait=<secs>`,
/// or none. Parsed by hand: the inbox is the only route with a query.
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
async fn status(State(app): State<App>, headers: HeaderMap) -> Json<v1::Status> {
    let (project, project_error) = match headers.get(specdev_api::ROOT_HEADER) {
        None => (None, None),
        Some(_) => match known_project(&app, &headers) {
            Ok(project) => (Some(project), None),
            Err(error) => (None, Some(error.to_string())),
        },
    };
    Json(v1::Status {
        version: env!("CARGO_PKG_VERSION").into(),
        api: v1::API.into(),
        model: app.inference.model(),
        decider: Some(app.inference.decider()),
        queue: app.inference.queue(),
        project,
        project_error,
        cache: Some(app.store.counts()),
    })
}

/// Server liveness plus a real round trip to the task store. Store failures
/// are data in a 200 response so one call always reports both components.
async fn health(State(app): State<App>) -> Json<v1::Health> {
    Json(v1::Health {
        version: env!("CARGO_PKG_VERSION").into(),
        uptime_s: app.started.elapsed().as_secs(),
        store: app.database.health().await,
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

async fn decide(
    State(app): State<App>,
    body: Result<Json<DecideRequest>, JsonRejection>,
) -> Result<Json<v1::DecideResponse>, ApiError> {
    let Json(request) = body?;
    Ok(Json(app.inference.decide(request).await?))
}

/// Rust code stats for paths spelled relative to the caller's working
/// directory (the root header), served from the per-file cache.
async fn code_stats(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<v1::CodeStatsRequest>, JsonRejection>,
) -> Result<Json<v1::CodeStats>, ApiError> {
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
async fn shutdown(State(app): State<App>) -> Json<v1::Shutdown> {
    tracing::info!("shutdown requested");
    app.shutdown.notify_one();
    Json(v1::Shutdown { stopping: true })
}

/// `POST /v1/mail/send`: a new thread, or a message into an existing one.
async fn mail_send(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<SendRequest>, JsonRejection>,
) -> Result<Json<Sent>, ApiError> {
    let caller = mail_caller(&app, &headers)?;
    let Json(request) = body?;
    Ok(Json(send(&app, caller.caller(), request).await?))
}

/// `GET /v1/mail/message/{id}`: the message, then seen for the reader.
async fn mail_message(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<MessageView>, ApiError> {
    let who = mail_caller(&app, &headers)?;
    Ok(Json(show(&app, who.caller(), &id).await?))
}

/// `GET /v1/mail/thread/{id}`: the thread with what was unseen, then the
/// whole thread seen for the reader.
async fn mail_thread(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<ThreadView>, ApiError> {
    let who = mail_caller(&app, &headers)?;
    Ok(Json(read_thread(&app, who.caller(), &id).await?))
}

/// `GET /v1/mail/inbox`: open threads with unseen messages. With the query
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
    if wait > v1::MAX_WAIT {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            code::BAD_REQUEST,
            format!("wait must be 0..={} seconds", v1::MAX_WAIT),
        ));
    }
    Ok(Json(poll_inbox(&app, who.caller(), wait).await?))
}

/// `POST /v1/mail/close`: `orch` only.
async fn mail_close(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<CloseRequest>, JsonRejection>,
) -> Result<Json<v1::Thread>, ApiError> {
    let who = mail_caller(&app, &headers)?;
    let Json(request) = body?;
    Ok(Json(
        close_thread(&app, who.caller(), &request.thread).await?,
    ))
}

/// What `POST /v1/mail/send` does, once the caller is known. A message into
/// an existing thread carries no subject or task.
async fn send(
    app: &App,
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
            app.mail
                .post(
                    caller,
                    Post {
                        thread,
                        to: request.to,
                        kind: request.kind,
                        body: request.body,
                        reply_to: request.reply_to,
                    },
                )
                .await?
        }
        None => {
            app.mail
                .create_thread(
                    caller,
                    NewThread {
                        to: request.to,
                        subject: request.subject,
                        task: request.task,
                        kind: request.kind,
                        body: request.body,
                    },
                )
                .await?
        }
    };
    Ok(Sent {
        id: message.id,
        thread: message.thread,
    })
}

/// What `GET /v1/mail/message/{id}` does: the message, then seen.
async fn show(
    app: &App,
    caller: Caller<'_>,
    id: &str,
) -> Result<MessageView, ApiError> {
    let view = app.mail.message(caller, id).await?;
    app.mail
        .mark_seen(caller, &view.message.thread, view.message.created)
        .await?;
    Ok(view)
}

/// What `GET /v1/mail/thread/{id}` does: the thread with what was unseen,
/// then the whole thread seen.
async fn read_thread(
    app: &App,
    caller: Caller<'_>,
    id: &str,
) -> Result<ThreadView, ApiError> {
    let view = app.mail.thread(caller, id).await?;
    if let Some(last) = view.messages.last() {
        app.mail.mark_seen(caller, id, last.created).await?;
    }
    Ok(view)
}

/// What `GET /v1/mail/inbox` does: ask until something new arrives, `wait`
/// seconds pass, or the server shuts down (which ends the poll at once).
async fn poll_inbox(
    app: &App,
    caller: Caller<'_>,
    wait: u64,
) -> Result<Inbox, ApiError> {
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

/// What `POST /v1/mail/close` does.
async fn close_thread(
    app: &App,
    caller: Caller<'_>,
    thread: &str,
) -> Result<v1::Thread, ApiError> {
    Ok(app.mail.close(caller, thread).await?)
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

/// One tracing line per request: method, path, status, and time; bodies and
/// the root header stay out of it. The full request (body included) goes to
/// the user-only call log instead (`specdev_api::calllog`).
async fn log(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let started = Instant::now();
    let ts_ms = calllog::now_ms();
    let logging = calllog::enabled();
    let root = header_text(request.headers(), specdev_api::ROOT_HEADER);
    let session = header_text(request.headers(), calllog::SESSION_HEADER)
        .or_else(|| root.clone());

    let (request, body) = if logging {
        let (parts, body) = request.into_parts();
        let Ok(bytes) = axum::body::to_bytes(body, BODY_LIMIT).await else {
            return ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                code::BAD_REQUEST,
                format!("request body exceeds {BODY_LIMIT} bytes"),
            )
            .into_response();
        };
        let text = (!bytes.is_empty())
            .then(|| String::from_utf8_lossy(&bytes).into_owned());
        (Request::from_parts(parts, Body::from(bytes)), text)
    } else {
        (request, None)
    };

    let mut response = next.run(request).await;
    let status = response.status();
    tracing::info!(
        %method,
        path,
        status = status.as_u16(),
        ms = started.elapsed().as_millis() as u64,
        "request"
    );
    if !logging {
        return response;
    }
    let mut error = None;
    if status.is_client_error() || status.is_server_error() {
        let (parts, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, usize::MAX)
            .await
            .unwrap_or_default();
        error = Some(match serde_json::from_slice::<ErrorBody>(&bytes) {
            Ok(ErrorBody { error }) => error.message,
            Err(_) => String::from_utf8_lossy(&bytes).into_owned(),
        });
        response = Response::from_parts(parts, Body::from(bytes));
    }
    let record = calllog::ServerCall {
        source: "server",
        ts_ms,
        ms: started.elapsed().as_millis() as u64,
        version: env!("CARGO_PKG_VERSION").into(),
        session,
        root,
        method: method.to_string(),
        path,
        status: status.as_u16(),
        request: body,
        error,
    };
    tokio::task::spawn_blocking(move || {
        if let Err(error) = calllog::append(&record) {
            tracing::warn!(%error, "call log not written");
        }
    });
    response
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;
    use specdev_api::v1::{MessageKind, ThreadStatus};
    use surrealdb::Surreal;
    use surrealdb::engine::any::Any;

    use super::*;
    use crate::mail::SurrealMail;
    use crate::testkit::scenario;
    use crate::worker::Config;

    /// A named agent of the test project.
    fn who(name: &'static str) -> Caller<'static> {
        Caller {
            project: "project",
            name,
        }
    }

    /// A request that starts a thread.
    fn prompt(body: &str) -> SendRequest {
        SendRequest {
            to: "coder".into(),
            body: body.into(),
            kind: MessageKind::Prompt,
            thread: None,
            subject: "Unit 2".into(),
            task: Some("task-store/2".into()),
            reply_to: None,
        }
    }

    async fn app(mail: Arc<dyn MailRepo>) -> App {
        let (inference, _worker) = Inference::spawn(Config {
            capacity: 8,
            deadline: Duration::from_secs(30),
            decider: None,
        });
        App {
            inference,
            store: Store::default(),
            database: Database::unconfigured(),
            mail,
            started: Instant::now(),
            shutdown: Arc::new(Notify::new()),
        }
    }

    /// An app whose mailbox is a fresh SurrealDB in memory.
    async fn memory_app() -> App {
        let db: Surreal<Any> =
            crate::testkit::memory_db(crate::testkit::MAIL_SCHEMA).await;
        app(Arc::new(SurrealMail::on(db))).await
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
    fn the_mail_flow_runs_through_the_repository() {
        scenario(async {
            let app = memory_app().await;
            let sent = send(&app, who("orch"), prompt("go")).await.unwrap();
            assert_eq!((sent.id.len(), sent.thread.len()), (6, 6));
            assert_eq!(
                (sent.id.as_bytes()[0], sent.thread.as_bytes()[0]),
                (b'm', b't')
            );

            // A reply into the thread, to its sender.
            let reply = send(
                &app,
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
            let shown = show(&app, who("coder"), &sent.id).await.unwrap();
            assert_eq!((shown.count, shown.thread.subject.as_str()), (2, "Unit 2"));
            assert_eq!(shown.message.id, sent.id);
            let inbox = poll_inbox(&app, who("coder"), 0).await.unwrap();
            assert!(inbox.threads.is_empty(), "the only message was orch's");

            // Reading a thread moves its cursor.
            let view = read_thread(&app, who("orch"), &sent.thread).await.unwrap();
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
                show(&app, who("stranger"), &sent.id)
                    .await
                    .unwrap_err()
                    .status,
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                read_thread(&app, who("stranger"), &sent.thread)
                    .await
                    .unwrap_err()
                    .status,
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                close_thread(&app, who("coder"), &sent.thread)
                    .await
                    .unwrap_err()
                    .status,
                StatusCode::FORBIDDEN
            );
            let closed =
                close_thread(&app, who("orch"), &sent.thread).await.unwrap();
            assert_eq!(closed.status, ThreadStatus::Closed);
            assert_eq!(closed.participants, ["orch", "coder"]);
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
            send(&app, who("orch"), prompt("wake up")).await.unwrap();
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
    fn without_a_store_every_mail_route_says_so() {
        scenario(async {
            let app =
                app(Arc::new(SurrealMail::new(Database::unconfigured()))).await;
            let unconfigured = StatusCode::SERVICE_UNAVAILABLE;
            assert_eq!(
                send(&app, who("orch"), prompt("go"))
                    .await
                    .unwrap_err()
                    .status,
                unconfigured
            );
            assert_eq!(
                show(&app, who("orch"), "mabcde").await.unwrap_err().status,
                unconfigured
            );
            assert_eq!(
                read_thread(&app, who("orch"), "tabcde")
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
                close_thread(&app, who("orch"), "tabcde")
                    .await
                    .unwrap_err()
                    .status,
                unconfigured
            );
            assert_eq!(
                send(&app, who("orch"), prompt("go"))
                    .await
                    .unwrap_err()
                    .code,
                code::STORE_UNCONFIGURED
            );
        });
    }
}

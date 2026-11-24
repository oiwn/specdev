//! The `/v1` routes. Every error is an HTTP status plus
//! `{"error": {"code", "message"}}` (see `specdev_api::v1::code`).

use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use specdev_api::calllog;
use specdev_api::trust::{self, IdentityError, Project};
use specdev_api::v1::{self, DecideRequest, ErrorBody, ErrorDetail, code};
use tokio::sync::Notify;

use crate::code::CodeError;
use crate::decide::DecideError;
use crate::store::Store;
use crate::worker::Inference;

/// Request bodies above this are refused before parsing.
const BODY_LIMIT: usize = 65_536;

/// Shared by every route; every part is a cheap clone of a shared handle.
#[derive(Clone)]
pub struct App {
    pub inference: Inference,
    pub store: Store,
    /// Notified by `POST /v1/shutdown`; `serve` waits on it.
    pub shutdown: Arc<Notify>,
}

pub fn router(app: App) -> Router {
    Router::new()
        .route(v1::STATUS, get(status))
        .route(v1::PROJECT, get(project))
        .route(v1::PROJECT_RESET, post(reset))
        .route(v1::DECIDE, post(decide))
        .route(v1::CODE_STATS, post(code_stats))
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

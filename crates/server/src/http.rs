//! The `/v1` routes. Every error is an HTTP status plus
//! `{"error": {"code", "message"}}` (see `specdev_api::v1::code`).

use std::time::Instant;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use specdev_api::trust::{self, IdentityError, Project};
use specdev_api::v1::{self, DecideRequest, ErrorBody, ErrorDetail, code};

use crate::store::Storage;
use crate::worker::{DecideError, Inference};

/// Request bodies above this are refused before parsing.
const BODY_LIMIT: usize = 65_536;

/// Shared by every route; both parts are cheap clones of shared handles.
#[derive(Clone)]
pub struct App {
    pub inference: Inference,
    pub storage: Storage,
}

pub fn router(app: App) -> Router {
    Router::new()
        .route(v1::STATUS, get(status))
        .route(v1::PROJECT, get(project))
        .route(v1::PROJECT_RESET, post(reset))
        .route(v1::DECIDE, post(decide))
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
            DecideError::Model(_) => Self::new(
                StatusCode::SERVICE_UNAVAILABLE,
                code::MODEL_UNAVAILABLE,
                message,
            ),
            DecideError::Internal(_) => Self::new(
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

/// Resolve the project and record it in the cache. A cache failure is
/// logged, never an identity error: the project is still known.
async fn known_project(
    app: &App,
    headers: &HeaderMap,
) -> Result<Project, IdentityError> {
    let project = resolve_project(headers)?;
    if let Ok(store) = app.storage.store()
        && let Err(error) = store.touch(&project).await
    {
        tracing::warn!(%error, "project row not recorded");
    }
    Ok(project)
}

fn storage_error(message: String) -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        code::STORAGE_UNAVAILABLE,
        message,
    )
}

/// Status never fails on identity: it reports the project or why there is
/// none, so the CLI can show both.
async fn status(State(app): State<App>, headers: HeaderMap) -> Json<v1::Status> {
    let (project, project_error) = match headers.get(specdev_api::ROOT_HEADER) {
        None => (None, None),
        Some(_) => match known_project(&app, &headers).await {
            Ok(project) => (Some(project), None),
            Err(error) => (None, Some(error.to_string())),
        },
    };
    Json(v1::Status {
        version: env!("CARGO_PKG_VERSION").into(),
        api: v1::API.into(),
        model: app.inference.model(),
        queue: app.inference.queue(),
        project,
        project_error,
        storage: Some(app.storage.status().await),
    })
}

async fn project(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<Project>, ApiError> {
    Ok(Json(known_project(&app, &headers).await?))
}

/// Drop the project's cached rows; they rebuild on the next request.
async fn reset(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<Project>, ApiError> {
    let project = resolve_project(&headers)?;
    let store = app.storage.store().map_err(storage_error)?;
    store.reset(&project.id).await.map_err(storage_error)?;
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

async fn not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        code::NOT_FOUND,
        "no such route; the CLI and specdev-server versions may not match",
    )
}

/// One line per request: method, path, status, and time. Bodies and the
/// root header stay out of logs.
async fn log(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let started = Instant::now();
    let response = next.run(request).await;
    tracing::info!(
        %method,
        path,
        status = response.status().as_u16(),
        ms = started.elapsed().as_millis() as u64,
        "request"
    );
    response
}

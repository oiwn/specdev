//! Bodies of the `/v1` routes. Breaking changes go to `/v2`; adding an
//! optional field is not breaking.
//!
//! - `GET /v1/status` → [`Status`]
//! - `GET /v1/project` → [`Project`](crate::trust::Project) (needs the root header)
//! - `POST /v1/project/reset` → [`Project`](crate::trust::Project): drops the
//!   project's cached rows (needs the root header)
//! - `POST /v1/decide` [`DecideRequest`] → [`DecideResponse`]
//!
//! Every error is an HTTP status plus an [`ErrorBody`].

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::trust::Project;

pub const STATUS: &str = "/v1/status";
pub const PROJECT: &str = "/v1/project";
pub const PROJECT_RESET: &str = "/v1/project/reset";
pub const DECIDE: &str = "/v1/decide";

/// API generation reported by [`Status::api`].
pub const API: &str = "v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    /// `specdev-server` crate version.
    pub version: String,
    pub api: String,
    pub model: Model,
    pub queue: Queue,
    /// The project for the root header, when one was sent and resolved.
    pub project: Option<Project>,
    /// Why there is no project; status itself never fails on identity.
    pub project_error: Option<String>,
    /// The cache. Absent from servers older than the storage task.
    #[serde(default)]
    pub storage: Option<Storage>,
}

/// The in-memory cache: empty after every server start.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Storage {
    /// `mem` (SurrealDB in memory).
    pub engine: String,
    pub schema: u32,
    pub projects: u64,
    pub files: u64,
    pub items: u64,
    /// Set when the store failed to open or to answer; the server keeps
    /// serving and storage-backed routes answer 503.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Model {
    /// `absent`, `loading`, `ready`, or `failed`.
    pub state: String,
    /// `cpu` or `metal`.
    pub device: String,
    /// An inference is running right now.
    pub active: bool,
    pub loads: usize,
    pub load_ms: f64,
    pub queue_wait_ms: f64,
    pub inference_ms: f64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Queue {
    /// Decide requests waiting for the worker.
    pub waiting: usize,
    pub capacity: usize,
    pub timeout_s: u64,
}

/// A TinyJev request: a state string plus up to 8 questions, each
/// `{"type": "boolean"|"choice"|"score", "instructions", "criteria"}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecideRequest {
    pub state: String,
    pub questions: Value,
}

/// Per question id: `{probabilities, top, confidence, score?}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecideResponse {
    pub answers: Map<String, Value>,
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
    /// 404: no such route; the server is older or newer than the client.
    pub const NOT_FOUND: &str = "not_found";
    /// 422: the body parsed but breaks a limit or rule.
    pub const INVALID: &str = "invalid_request";
    /// 500: inference failed on a loaded model.
    pub const INTERNAL: &str = "internal";
    /// 503 with `Retry-After`: the decide queue is full.
    pub const BUSY: &str = "busy";
    /// 503: the model is absent or failed to load.
    pub const MODEL_UNAVAILABLE: &str = "model_unavailable";
    /// 503: the cache failed to open or to answer.
    pub const STORAGE_UNAVAILABLE: &str = "storage_unavailable";
    /// 504: the request waited past the server deadline.
    pub const DEADLINE: &str = "deadline";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_from_a_server_without_storage_still_parses() {
        let old = r#"{"version":"0.1.0","api":"v1","model":{"state":"absent","device":"cpu","active":false,"loads":0,"load_ms":0.0,"queue_wait_ms":0.0,"inference_ms":0.0,"error":null},"queue":{"waiting":0,"capacity":8,"timeout_s":30},"project":null,"project_error":null}"#;
        let status: Status = serde_json::from_str(old).unwrap();
        assert!(status.storage.is_none());
    }
}

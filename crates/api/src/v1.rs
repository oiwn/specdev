//! Bodies of the `/v1` routes. Breaking changes go to `/v2`; adding an
//! optional field is not breaking.
//!
//! - `GET /v1/status` → [`Status`]
//! - `GET /v1/project` → [`Project`](crate::trust::Project) (needs the root header)
//! - `POST /v1/project/reset` → [`Project`](crate::trust::Project): drops the
//!   project's cache (needs the root header)
//! - `POST /v1/decide` [`DecideRequest`] → [`DecideResponse`]
//! - `POST /v1/code/stats` [`CodeStatsRequest`] → [`CodeStats`] (needs the
//!   root header)
//! - `POST /v1/shutdown` → [`Shutdown`]: the server stops gracefully
//!
//! Every error is an HTTP status plus an [`ErrorBody`].

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::trust::Project;

pub const STATUS: &str = "/v1/status";
pub const PROJECT: &str = "/v1/project";
pub const PROJECT_RESET: &str = "/v1/project/reset";
pub const DECIDE: &str = "/v1/decide";
pub const CODE_STATS: &str = "/v1/code/stats";
pub const SHUTDOWN: &str = "/v1/shutdown";

/// API generation reported by [`Status::api`].
pub const API: &str = "v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    /// `specdev-server` crate version.
    pub version: String,
    pub api: String,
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
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// 503: no `OPENROUTER_API_KEY`, so the server has no decider.
    pub const DECIDER_UNCONFIGURED: &str = "decider_unconfigured";
    /// 502: the hosted decider refused or failed the request.
    pub const UPSTREAM: &str = "upstream";
    /// 504: the request waited past the server deadline.
    pub const DEADLINE: &str = "deadline";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_from_a_server_without_a_cache_still_parses() {
        let old = r#"{"version":"0.1.0","api":"v1","model":{"state":"absent","device":"cpu","active":false,"loads":0,"load_ms":0.0,"queue_wait_ms":0.0,"inference_ms":0.0,"error":null},"queue":{"waiting":0,"capacity":8,"timeout_s":30},"project":null,"project_error":null}"#;
        let status: Status = serde_json::from_str(old).unwrap();
        assert!(status.cache.is_none());
        assert!(status.decider.is_none(), "pre-0.3 server");
    }
}

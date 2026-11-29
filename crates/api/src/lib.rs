//! The contract between the `specdev` CLI and `specdev-server`: HTTP/1.1 +
//! JSON over a user-only Unix socket. Both sides use these types, paths, and
//! rules, so the wire format has one definition.
//!
//! - [`calllog`]: the event log both binaries append to.
//! - [`event`]: the telemetry envelope, the shape of every line of it.
//! - [`export`]: portable store backups and their import reports.
//! - [`paths`]: `~/.specdev`, the socket path, and root-relative path checks.
//! - [`pipeline`]: the task lifecycle's legal status and stage moves.
//! - [`project`]: project metadata stored in the task store.
//! - [`task`]: stored tasks, their history and links, and route bodies.
//! - [`trust`]: which project a request is for, from the trusted roots that
//!   `specdev init` writes.
//! - [`routes`]: request, response, and error bodies of the HTTP routes.

pub mod calllog;
pub mod event;
pub mod export;
pub mod paths;
pub mod pipeline;
pub mod project;
pub mod routes;
pub mod task;
pub mod trust;

/// Header carrying the caller's working directory (`$PWD`). The server maps
/// it to the longest trusted root that contains it.
pub const ROOT_HEADER: &str = "specdev-root";

/// Header carrying the caller's agent name for the mail routes
/// (`[a-z0-9-]{1,32}`, see [`routes::valid_agent`]). Coordination, not security.
pub const AGENT_HEADER: &str = "specdev-agent";

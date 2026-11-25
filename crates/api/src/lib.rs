//! The contract between the `specdev` CLI and `specdev-server`: HTTP/1.1 +
//! JSON over a user-only Unix socket. Both sides use these types, paths, and
//! rules, so the wire format has one definition.
//!
//! - [`calllog`]: the call log both binaries append to.
//! - [`paths`]: `~/.specdev`, the socket path, and root-relative path checks.
//! - [`trust`]: which project a request is for, from the trusted roots that
//!   `specdev init` writes.
//! - [`v1`]: request, response, and error bodies of the `/v1` routes.

pub mod calllog;
pub mod paths;
pub mod trust;
pub mod v1;

/// Header carrying the caller's working directory (`$PWD`). The server maps
/// it to the longest trusted root that contains it.
pub const ROOT_HEADER: &str = "specdev-root";

/// Header carrying the caller's agent name for the mail routes
/// (`[a-z0-9-]{1,32}`, see [`v1::valid_agent`]). Coordination, not security.
pub const AGENT_HEADER: &str = "specdev-agent";

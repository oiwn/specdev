//! Errors from talking to herdr.

use std::path::PathBuf;

/// Error codes herdr returns that callers branch on. herdr has more; any
/// code arrives as a string in [`Error::Herdr`], so new ones never break
/// parsing.
pub mod code {
    pub const SERVER_NOT_RUNNING: &str = "server_not_running";
    pub const AGENT_NAME_TAKEN: &str = "agent_name_taken";
    pub const AGENT_PANE_BUSY: &str = "agent_pane_busy";
    pub const AGENT_BLOCKED: &str = "agent_blocked";
    pub const TIMEOUT: &str = "timeout";
}

#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// Nothing listens on the socket: the session is stopped.
    #[error("no herdr server is running at {}", socket.display())]
    ServerNotRunning { socket: PathBuf },
    /// The server speaks another protocol version than this client.
    #[error(
        "herdr {version} speaks protocol {got}; this client supports protocol {expected}"
    )]
    Protocol {
        expected: u32,
        got: u32,
        version: String,
    },
    /// herdr answered with an error body.
    #[error("herdr: {code}: {message}")]
    Herdr { code: String, message: String },
    /// The `herdr` binary could not be started.
    #[error("{0}")]
    Spawn(String),
    #[error("herdr socket: {0}")]
    Io(#[from] std::io::Error),
    /// The answer was not the JSON this client expects.
    #[error("herdr answer not understood: {0}")]
    Decode(String),
}

impl Error {
    /// Whether this is a herdr error body with `code`, or the client-side
    /// equivalent (`server_not_running`).
    pub fn is(&self, wanted: &str) -> bool {
        match self {
            Self::Herdr { code, .. } => code == wanted,
            Self::ServerNotRunning { .. } => wanted == code::SERVER_NOT_RUNNING,
            _ => false,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

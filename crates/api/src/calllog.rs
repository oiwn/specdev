//! The event log both binaries append to: one JSON line per event
//! ([`event::Envelope`]) in `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (UTC
//! month). Lines keep arguments and paths, so the files live only in the
//! user's home, mode 0600.
//!
//! The CLI writes one `cli.call` event per invocation; the server one
//! `server.request` event per request and one per mail operation. Before
//! they wrote events, the CLI wrote [`CliCall`]: such lines have no `v`.
//!
//! On by default; `SPECDEV_CALL_LOG=0` turns it off for either binary.
//! Callers swallow write errors: logging never changes a result.

use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// Header carrying the caller's session, so server lines join CLI lines.
pub const SESSION_HEADER: &str = "specdev-session";

/// Header carrying the caller's request id (an [`event::request_id`]), so
/// the server's lines join the CLI call they serve.
pub const REQUEST_HEADER: &str = "specdev-request";

/// False when `SPECDEV_CALL_LOG=0`.
pub fn enabled() -> bool {
    std::env::var_os("SPECDEV_CALL_LOG").is_none_or(|value| value != "0")
}

/// `SPECDEV_SESSION` when set and non-empty, else the project root.
pub fn session(root: &Path) -> String {
    match std::env::var("SPECDEV_SESSION") {
        Ok(session) if !session.is_empty() => session,
        _ => root.display().to_string(),
    }
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// The log file for the UTC month containing `ms`.
pub fn file_for(ms: u64) -> PathBuf {
    crate::paths::home()
        .join("logs")
        .join(format!("calls-{}.jsonl", month(ms)))
}

/// Append one record as a single line. One `write_all` on an O_APPEND file,
/// so lines from concurrent CLIs and the server don't interleave.
pub fn append(record: &impl Serialize) -> io::Result<()> {
    let path = file_for(now_ms());
    if let Some(dir) = path.parent() {
        DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let mut line = serde_json::to_vec(record)?;
    line.push(b'\n');
    OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(&path)?
        .write_all(&line)
}

/// A line the CLI wrote before it wrote events: one `specdev` invocation.
#[derive(Debug, Serialize)]
pub struct CliCall {
    pub source: &'static str,
    pub ts_ms: u64,
    pub ms: u64,
    pub version: String,
    pub session: String,
    pub cwd: String,
    /// Arguments after the binary name, prose included.
    pub argv: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    pub exit: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// `YYYY-MM` in UTC: the date of the RFC 3339 datetime.
fn month(ms: u64) -> String {
    crate::event::at(ms)[..7].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400_000;

    #[test]
    fn months_at_boundaries() {
        assert_eq!(month(0), "1970-01");
        assert_eq!(month(31 * DAY - 1), "1970-01");
        assert_eq!(month(31 * DAY), "1970-02");
        // 2024-02-29 (leap day) and 2024-03-01.
        assert_eq!(month(19_782 * DAY), "2024-02");
        assert_eq!(month(19_783 * DAY), "2024-03");
        // 2025-12-31 23:59:59.999 and 2026-01-01.
        assert_eq!(month(20_454 * DAY - 1), "2025-12");
        assert_eq!(month(20_454 * DAY), "2026-01");
    }

    #[test]
    fn records_skip_absent_fields() {
        let call = CliCall {
            source: "cli",
            ts_ms: 1,
            ms: 2,
            version: "0".into(),
            session: "s".into(),
            cwd: "/p".into(),
            argv: vec!["task".into(), "show".into()],
            stdin: None,
            exit: 0,
            error: None,
            kind: None,
        };
        let json = serde_json::to_string(&call).unwrap();
        assert!(json.starts_with(r#"{"source":"cli""#), "{json}");
        assert!(!json.contains("stdin") && !json.contains("error"), "{json}");
    }
}

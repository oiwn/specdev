//! The call log both binaries write: one JSON line per `specdev` invocation
//! (`source: "cli"`) and per `specdev-server` request (`source: "server"`),
//! in `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (UTC month). Raw data for
//! later analysis of how agents use specdev; it keeps full arguments and
//! request bodies, so it lives only in the user's home, mode 0600.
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

/// One `specdev` invocation.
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

/// One `specdev-server` request.
#[derive(Debug, Serialize)]
pub struct ServerCall {
    pub source: &'static str,
    pub ts_ms: u64,
    pub ms: u64,
    pub version: String,
    pub session: Option<String>,
    pub root: Option<String>,
    pub method: String,
    pub path: String,
    pub status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `YYYY-MM` in UTC (civil-from-days, Howard Hinnant's algorithm).
fn month(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524
        - day_of_era / 146_096)
        / 365;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}")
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

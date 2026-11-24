//! One call-log line per `specdev` invocation (`specdev_api::calllog`):
//! full argv, `decide` stdin, exit code, error text, and timing. Off with
//! `SPECDEV_CALL_LOG=0` or `[log] calls = false`. Never changes a result:
//! every failure here is swallowed.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use specdev_api::calllog::{self, CliCall};

use crate::Error;
use crate::config::Config;

static STDIN: OnceLock<String> = OnceLock::new();

/// Keep a command's stdin for the log (`decide` reads its request there).
#[cfg_attr(not(feature = "service"), allow(dead_code))]
pub fn record_stdin(input: &str) {
    let _ = STDIN.set(input.to_string());
}

pub struct Call {
    ts_ms: u64,
    started: Instant,
    argv: Vec<String>,
}

impl Call {
    pub fn start() -> Self {
        Self {
            ts_ms: calllog::now_ms(),
            started: Instant::now(),
            argv: std::env::args_os()
                .skip(1)
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
        }
    }

    /// A command's outcome: exit 0 or 1 with the error.
    pub fn finish(self, error: Option<&Error>) {
        let exit = i32::from(error.is_some());
        self.write(exit, error.map(ToString::to_string), error.map(kind));
    }

    /// clap's outcome: a usage error, or help and version (no error).
    pub fn finish_clap(self, error: &clap::Error) {
        use clap::error::ErrorKind;
        let message = match error.kind() {
            ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => None,
            _ => Some(error.render().to_string()),
        };
        self.write(error.exit_code(), message, Some("clap"));
    }

    fn write(self, exit: i32, error: Option<String>, kind: Option<&str>) {
        if !calllog::enabled()
            || Config::load(Path::new("")).is_ok_and(|config| !config.log.calls)
        {
            return;
        }
        let root = crate::trust::project_root()
            .unwrap_or_else(|_| Path::new(".").to_path_buf());
        let record = CliCall {
            source: "cli",
            ts_ms: self.ts_ms,
            ms: self.started.elapsed().as_millis() as u64,
            version: env!("CARGO_PKG_VERSION").into(),
            session: calllog::session(&root),
            cwd: root.display().to_string(),
            argv: self.argv,
            stdin: STDIN.get().cloned(),
            exit,
            error,
            kind: kind.map(str::to_string),
        };
        let _ = calllog::append(&record);
    }
}

fn kind(error: &Error) -> &'static str {
    match error {
        Error::Io(_) => "io",
        Error::Config(_) => "config",
        Error::Output(_) => "output",
        Error::Usage(_) => "usage",
        Error::Diagnostic(_) => "diagnostic",
        Error::CheckFailed(_) => "check_failed",
        Error::Service(_) => "service",
        #[cfg(feature = "herdr")]
        Error::Herdr(_) => "herdr",
    }
}

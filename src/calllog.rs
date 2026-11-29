//! One telemetry line per `specdev` invocation: the `cli.call` event
//! (`specdev_api::event::Envelope`) with the whole call — the arguments,
//! the exit code, the error text, and the timing — appended to
//! `~/.specdev/logs/calls-YYYY-MM.jsonl`. A `--body` value and stdin are
//! logged as their length only. Off with `SPECDEV_CALL_LOG=0` or
//! `[log] calls = false`. Never changes a result: every failure here is
//! swallowed.
//!
//! - `outcome` is `refused` when a rule said no (`error_code` `usage`,
//!   `diagnostic`, `check_failed`, or `clap` for a flag clap rejected)
//!   and `error` when something broke (`io`, `config`, `output`,
//!   `service`, `health`, `herdr`). `summary` is the command line, then
//!   `→` and the error text.
//! - `actor` is the name of `msg --as` or `task --as`, else
//!   `SPECDEV_AGENT`, else `operator`.
//! - `project` is the trusted project containing the working directory,
//!   as the server resolves it; outside every trusted root it is that
//!   directory as its own project.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use specdev_api::calllog;
use specdev_api::event::{self, CliCall, Data, Envelope, Outcome, Project, Source};
use specdev_api::routes;
use specdev_api::trust;

use crate::Error;
use crate::config::Config;

static STDIN_CHARS: OnceLock<usize> = OnceLock::new();
static REQUEST: OnceLock<String> = OnceLock::new();

/// Keep the length of a command's stdin for the log: `decide` reads its
/// request there, `msg` a message body. The text is never logged.
pub fn record_stdin(input: &str) {
    let _ = STDIN_CHARS.set(input.chars().count());
}

/// The id shared by this call's event and the server requests it makes
/// (the `specdev-request` header), so the server's events join it.
pub fn request_id() -> &'static str {
    REQUEST.get_or_init(event::request_id)
}

pub struct Call {
    /// When the call started, in milliseconds since the epoch.
    started_ms: u64,
    started: Instant,
    argv: Vec<String>,
}

impl Call {
    pub fn start() -> Self {
        Self {
            started_ms: calllog::now_ms(),
            started: Instant::now(),
            argv: std::env::args_os()
                .skip(1)
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
        }
    }

    /// A command's outcome: exit 0, or 1 with the error. `actor` is the
    /// name it ran as (`msg --as` or `task --as`).
    pub fn finish(self, actor: Option<&str>, error: Option<&Error>) {
        let failure = error.map(|error| {
            let (code, outcome) = classify(error);
            (code, outcome, error.to_string())
        });
        self.write(actor, i32::from(error.is_some()), failure);
    }

    /// clap's outcome: a usage error, or help and version (no error).
    pub fn finish_clap(self, error: &clap::Error) {
        use clap::error::ErrorKind;
        let failure = match error.kind() {
            ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => None,
            _ => Some(("clap", Outcome::Refused, error.render().to_string())),
        };
        self.write(None, error.exit_code(), failure);
    }

    fn write(
        self,
        explicit: Option<&str>,
        exit: i32,
        failure: Option<(&'static str, Outcome, String)>,
    ) {
        if !calllog::enabled()
            || Config::load(Path::new("")).is_ok_and(|config| !config.log.calls)
        {
            return;
        }
        let root = crate::trust::project_root()
            .unwrap_or_else(|_| Path::new(".").to_path_buf());
        let argv = masked(self.argv);
        let mut summary = one_line(&argv.join(" "));
        if let Some((_, _, text)) = &failure {
            if !summary.is_empty() {
                summary.push_str(" → ");
            }
            summary.push_str(&one_line(text));
        }
        let data = Data::CliCall(CliCall {
            argv,
            exit,
            version: env!("CARGO_PKG_VERSION").into(),
            cwd: root.display().to_string(),
            stdin_chars: STDIN_CHARS.get().copied(),
        });
        let record = Envelope {
            actor: actor(explicit),
            session: calllog::session(&root),
            project: Some(project(&root)),
            request: request_id().to_string(),
            outcome: failure
                .as_ref()
                .map_or(Outcome::Ok, |(_, outcome, _)| *outcome),
            error_code: failure.as_ref().map(|(code, _, _)| (*code).to_string()),
            ms: self.started.elapsed().as_millis() as u64,
            summary,
            ..Envelope::new(self.started_ms, Source::Cli, data)
        };
        let _ = calllog::append(&record);
    }
}

/// The `error_code` and `outcome` of a failed command.
fn classify(error: &Error) -> (&'static str, Outcome) {
    match error {
        Error::Io(_) => ("io", Outcome::Error),
        Error::Config(_) => ("config", Outcome::Error),
        Error::Output(_) => ("output", Outcome::Error),
        Error::Usage(_) => ("usage", Outcome::Refused),
        Error::Diagnostic(_) => ("diagnostic", Outcome::Refused),
        Error::CheckFailed(_) => ("check_failed", Outcome::Refused),
        Error::Service(_) => ("service", Outcome::Error),
        Error::Unhealthy => ("health", Outcome::Error),
        #[cfg(feature = "herdr")]
        Error::Herdr(_) => ("herdr", Outcome::Error),
    }
}

/// The actor: the name the command ran as, else `SPECDEV_AGENT`, else the
/// operator. A name that isn't an agent name is not kept.
fn actor(explicit: Option<&str>) -> String {
    let env = std::env::var("SPECDEV_AGENT").ok();
    explicit
        .map(str::to_string)
        .or(env)
        .filter(|name| routes::valid_agent(name))
        .unwrap_or_else(|| event::OPERATOR.to_string())
}

/// The project of the directory `specdev` ran in: the trusted root that
/// contains it, as the server resolves it; outside every trusted root,
/// the directory as its own project.
pub(crate) fn project(root: &Path) -> Project {
    // Commands pass `""` for "the current directory". A relative root can't
    // be matched against the trust file, and `Project::at` can't derive a
    // slug from it, so every project would share the fallback id `project`.
    let absolute;
    let root = if root.is_absolute() {
        root
    } else {
        absolute = std::env::current_dir()
            .map(|dir| {
                if root.as_os_str().is_empty() {
                    dir.clone()
                } else {
                    dir.join(root)
                }
            })
            .unwrap_or_else(|_| root.to_path_buf());
        absolute.as_path()
    };
    let trusted = trust::load_trusted(&trust::trust_file()).unwrap_or_default();
    let found = root
        .to_str()
        .and_then(|root| trust::resolve(Some(root), &trusted).ok());
    let found = found.unwrap_or_else(|| trust::Project::at(root));
    Project {
        id: found.id,
        name: found.name,
    }
}

/// `argv` with every `--body` value replaced by its length: a message
/// body is not logged.
fn masked(argv: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(argv.len());
    let mut body = false;
    for arg in argv {
        if body {
            out.push(length(&arg));
            body = false;
        } else if arg == "--body" {
            out.push(arg);
            body = true;
        } else if let Some(value) = arg.strip_prefix("--body=") {
            out.push(format!("--body={}", length(value)));
        } else {
            out.push(arg);
        }
    }
    out
}

/// `<n chars>`.
fn length(text: &str) -> String {
    format!("<{} chars>", text.chars().count())
}

/// `text` on one line: runs of whitespace become one space.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The arguments after `masked`, joined by spaces.
    fn line(args: &[&str]) -> String {
        masked(args.iter().map(|arg| (*arg).to_string()).collect()).join(" ")
    }

    #[test]
    fn an_empty_root_means_the_current_directory() {
        // `specdev tui` passes `""`; it must not fall back to the shared id.
        let here = std::env::current_dir().unwrap();
        assert_eq!(project(Path::new("")), project(&here));
        assert_ne!(project(Path::new("")).id, "project");
    }

    #[test]
    fn body_values_become_their_length_in_both_spellings() {
        assert_eq!(
            line(&["msg", "send", "--to", "coder", "--body", "secret words"]),
            "msg send --to coder --body <12 chars>"
        );
        assert_eq!(
            line(&["msg", "reply", "mxyz01", "--body=secret"]),
            "msg reply mxyz01 --body=<6 chars>"
        );
        // Every body of a call, counted in characters, not bytes.
        assert_eq!(
            line(&["--body", "--body", "--body=x", "--body", "é"]),
            "--body <6 chars> --body=<1 chars> --body <1 chars>"
        );
        // Nothing to hide: arguments stay as typed, a dangling flag stays.
        assert_eq!(
            line(&["task", "block", "x", "--reason", "why it waits", "--body"]),
            "task block x --reason why it waits --body"
        );
        assert_eq!(line(&[]), "");
    }

    #[test]
    fn summaries_are_one_line() {
        assert_eq!(one_line("  a\t b\n\n c "), "a b c");
        assert_eq!(one_line(""), "");
    }

    #[test]
    fn failures_are_refusals_or_errors_with_their_code() {
        let cases = [
            (Error::Usage("no".into()), "usage", Outcome::Refused),
            (Error::CheckFailed(2), "check_failed", Outcome::Refused),
            (Error::Io(std::io::Error::other("x")), "io", Outcome::Error),
            (Error::Config("x".into()), "config", Outcome::Error),
            (Error::Output("x".into()), "output", Outcome::Error),
            (Error::Service("down".into()), "service", Outcome::Error),
            (Error::Unhealthy, "health", Outcome::Error),
        ];
        for (error, code, outcome) in cases {
            assert_eq!(classify(&error), (code, outcome), "{error}");
        }
    }
}

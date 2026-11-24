//! Commands served by `specdev-server` (the `service` feature), plus
//! `service start|stop`, which run and stop it. Nothing else starts the
//! server: when it isn't running, the other commands fail with the command
//! that starts it.

mod client;

use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use specdev_api::v1::{self, DecideRequest, DecideResponse, Status};

use crate::Error;
use crate::output::{self, Format, Report};
pub use client::Client;

/// The server binary's name; see `server_binary` for where it is found.
const SERVER_BIN: &str = "specdev-server";

/// The server's log under `~/.specdev/` when started by `service start`.
const SERVER_LOG: &str = "logs/server.log";

/// How long `start` waits for the socket and `stop` for it to go away.
const LIFECYCLE_TIMEOUT: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(50);

/// How long `specdev status` waits for the server's answer.
const PRESENCE_TIMEOUT: Duration = Duration::from_millis(300);

/// `specdev service start`: run `specdev-server serve` in the background,
/// detached from this terminal, and wait until it answers.
pub fn start(format: Format) -> Result<(), Error> {
    let client = Client::from_env()?;
    let log = specdev_api::paths::home().join(SERVER_LOG);
    if client.is_running() {
        let status: Status = client.get(v1::STATUS)?;
        return output::emit(
            &lifecycle("already running", &client, status, &log),
            format,
        );
    }

    if let Some(dir) = log.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log)?;
    let bin = server_binary();
    let mut child = Command::new(&bin)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out)
        // Its own process group: Ctrl-C in this terminal doesn't reach it.
        .process_group(0)
        .spawn()
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => Error::Service(format!(
                "`{}` not found (looked next to specdev and on PATH); install it with `cargo install {SERVER_BIN}`",
                bin.display()
            )),
            _ => Error::Service(format!("starting {}: {err}", bin.display())),
        })?;

    let deadline = Instant::now() + LIFECYCLE_TIMEOUT;
    while !client.is_running() {
        if let Some(exit) = child.try_wait()? {
            return Err(Error::Service(format!(
                "{SERVER_BIN} exited at startup ({exit}); see {}{}",
                log.display(),
                log_tail(&log)
            )));
        }
        if Instant::now() >= deadline {
            return Err(Error::Service(format!(
                "{SERVER_BIN} did not answer within {} s; see {}",
                LIFECYCLE_TIMEOUT.as_secs(),
                log.display()
            )));
        }
        std::thread::sleep(POLL);
    }
    let status: Status = client.get(v1::STATUS)?;
    output::emit(&lifecycle("started", &client, status, &log), format)
}

/// `SPECDEV_SERVER_BIN` when set, else the binary next to this one, else
/// whatever `PATH` finds.
fn server_binary() -> PathBuf {
    if let Some(bin) = std::env::var_os("SPECDEV_SERVER_BIN")
        && !bin.is_empty()
    {
        return PathBuf::from(bin);
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(SERVER_BIN)))
        .filter(|sibling| sibling.is_file())
        .unwrap_or_else(|| PathBuf::from(SERVER_BIN))
}

/// The last lines of the server log, for a startup failure message.
fn log_tail(log: &Path) -> String {
    let text = fs::read_to_string(log).unwrap_or_default();
    let lines: Vec<&str> = text.lines().rev().take(5).collect();
    if lines.is_empty() {
        return String::new();
    }
    let tail: Vec<&str> = lines.into_iter().rev().collect();
    format!(":\n{}", tail.join("\n"))
}

/// `specdev service stop`: ask the server to shut down and wait until its
/// socket is gone.
pub fn stop(format: Format) -> Result<(), Error> {
    let client = Client::from_env()?;
    let socket = client.socket().display().to_string();
    if !client.is_running() {
        return output::emit(
            &StopReport {
                state: "not running",
                socket,
            },
            format,
        );
    }
    let _: v1::Shutdown = client.post(v1::SHUTDOWN, &Value::Null)?;
    let deadline = Instant::now() + LIFECYCLE_TIMEOUT;
    while client.is_running() || client.socket().exists() {
        if Instant::now() >= deadline {
            return Err(Error::Service(format!(
                "{SERVER_BIN} is still shutting down after {} s (a running inference finishes first)",
                LIFECYCLE_TIMEOUT.as_secs()
            )));
        }
        std::thread::sleep(POLL);
    }
    output::emit(
        &StopReport {
            state: "stopped",
            socket,
        },
        format,
    )
}

fn lifecycle(
    state: &'static str,
    client: &Client,
    status: Status,
    log: &Path,
) -> StartReport {
    StartReport {
        state,
        version: status.version,
        device: status.model.device,
        model: status.model.state,
        socket: client.socket().display().to_string(),
        log: log.display().to_string(),
    }
}

#[derive(Serialize)]
struct StartReport {
    /// `started` or `already running`.
    state: &'static str,
    version: String,
    device: String,
    /// Model state: `absent`, `loading`, `ready`, or `failed`.
    model: String,
    socket: String,
    /// Where `service start` sends the server's output.
    log: String,
}

impl Report for StartReport {
    fn text(&self) -> String {
        format!(
            "{SERVER_BIN} {} {} on {} (decider {} on {})\nlog: {}",
            self.version,
            self.state,
            self.socket,
            self.model,
            self.device,
            self.log
        )
    }
}

#[derive(Serialize)]
struct StopReport {
    /// `stopped` or `not running`.
    state: &'static str,
    socket: String,
}

impl Report for StopReport {
    fn text(&self) -> String {
        format!("{SERVER_BIN} {} ({})", self.state, self.socket)
    }
}

/// Whether the server is up, for `specdev status`. Never an error: a
/// missing or slow server is just reported.
#[derive(Serialize)]
pub struct Presence {
    pub running: bool,
    pub version: Option<String>,
    pub device: Option<String>,
    pub error: Option<String>,
}

impl Presence {
    pub fn line(&self) -> String {
        match (&self.version, &self.error) {
            (Some(version), _) => format!(
                "up ({SERVER_BIN} {version}, {})",
                self.device.as_deref().unwrap_or("?")
            ),
            (None, Some(error)) => format!("not answering ({error})"),
            (None, None) => {
                "not running (start with `specdev service start`)".into()
            }
        }
    }
}

pub fn presence() -> Presence {
    let mut presence = Presence {
        running: false,
        version: None,
        device: None,
        error: None,
    };
    let Ok(client) = Client::from_env() else {
        return presence;
    };
    if !client.is_running() {
        return presence;
    }
    presence.running = true;
    match client
        .with_timeout(PRESENCE_TIMEOUT)
        .get::<Status>(v1::STATUS)
    {
        Ok(status) => {
            presence.version = Some(status.version);
            presence.device = Some(status.model.device);
        }
        Err(error) => presence.error = Some(error.to_string()),
    }
    presence
}

/// `specdev service status`: server, model, queue, and this directory's
/// project as the server sees it.
pub fn status(format: Format) -> Result<(), Error> {
    let client = Client::from_env()?;
    let status: Status = client.get(v1::STATUS)?;
    output::emit(
        &StatusReport {
            socket: client.socket().display().to_string(),
            status,
        },
        format,
    )
}

#[derive(Serialize)]
struct StatusReport {
    socket: String,
    #[serde(flatten)]
    status: Status,
}

impl Report for StatusReport {
    fn text(&self) -> String {
        let Status {
            version,
            api,
            model,
            decider,
            queue,
            project,
            project_error,
            cache,
        } = &self.status;
        let mut lines = vec![format!(
            "specdev-server {version} (api {api}) on {}",
            self.socket
        )];
        let model_line = match decider {
            Some(decider) => {
                let mut line = if decider.configured {
                    format!("decider: {} (ready)", decider.model)
                } else {
                    format!(
                        "decider: {} (not configured: no OPENROUTER_API_KEY)",
                        decider.model
                    )
                };
                if decider.calls > 0 {
                    line.push_str(&format!(
                        ", {} calls, last {:.0} ms, {} total",
                        decider.calls,
                        decider.last_ms,
                        usd(decider.total_cost_usd)
                    ));
                }
                if decider.active {
                    line.push_str(", busy");
                }
                line
            }
            // Pre-0.3 servers report only the local-model shape.
            None => {
                let mut line =
                    format!("model: {} on {}", model.state, model.device);
                if model.loads > 0 {
                    line.push_str(&format!(
                        ", loaded in {:.0} ms, last inference {:.0} ms",
                        model.load_ms, model.inference_ms
                    ));
                }
                if model.active {
                    line.push_str(", busy");
                }
                line
            }
        };
        lines.push(model_line);
        let error = decider
            .as_ref()
            .and_then(|decider| decider.error.as_ref())
            .or(model.error.as_ref());
        if let Some(error) = error {
            lines.push(format!("decider error: {error}"));
        }
        lines.push(format!(
            "queue: {} waiting of {}, deadline {} s",
            queue.waiting, queue.capacity, queue.timeout_s
        ));
        lines.push(match (project, project_error) {
            (Some(project), _) => format!(
                "project: {} ({}, id {})",
                project.name,
                project.root.display(),
                project.id
            ),
            (None, Some(error)) => format!("project: none ({error})"),
            (None, None) => "project: none".to_string(),
        });
        if let Some(cache) = cache {
            lines.push(format!(
                "cache: {}, {}, {}",
                count(cache.projects, "project"),
                count(cache.files, "file"),
                count(cache.functions, "function")
            ));
        }
        lines.join("\n")
    }
}

fn count(n: u64, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// A USD total with enough precision for a single decision: cents would
/// round a real cost (`$0.0000315`) to `$0.0000`. Eight decimals, trailing
/// zeros trimmed, and at least cents so a whole amount still reads as money.
fn usd(value: f64) -> String {
    let text = format!("{value:.8}");
    let trimmed = text.trim_end_matches('0');
    let text = match trimmed.strip_suffix('.') {
        Some(whole) => format!("{whole}.00"),
        None => trimmed.to_string(),
    };
    format!("${text}")
}

/// `specdev decide`: a JSON request on stdin (`{"state": "...",
/// "questions": {...}}`), advisory answers with probabilities on stdout.
pub fn decide(format: Format) -> Result<(), Error> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    crate::calllog::record_stdin(&input);
    let request = parse_request(&input)?;
    let response: DecideResponse =
        Client::from_env()?.post(v1::DECIDE, &request)?;
    output::emit(&DecideReport(response), format)
}

fn parse_request(input: &str) -> Result<DecideRequest, Error> {
    let value: Value = serde_json::from_str(input).map_err(|err| {
        Error::Usage(format!("stdin is not a JSON request: {err}"))
    })?;
    let state = value
        .get("state")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Usage("request needs a string \"state\"".into()))?;
    let questions = value
        .get("questions")
        .filter(|questions| questions.is_object())
        .ok_or_else(|| {
            Error::Usage("request needs a \"questions\" object".into())
        })?;
    Ok(DecideRequest {
        state: state.to_string(),
        questions: questions.clone(),
    })
}

/// JSON keeps the full answer shape; text is one line per question; toon is
/// the compact agent format.
#[derive(Serialize)]
#[serde(transparent)]
struct DecideReport(DecideResponse);

impl Report for DecideReport {
    fn text(&self) -> String {
        let mut lines = Vec::new();
        for (id, answer) in &self.0.answers {
            let top = answer["top"].as_str().unwrap_or("?");
            let top_p = answer["probabilities"]
                .get(top)
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            // A noul answer is the probability itself and the model sends no
            // separate confidence; omit it rather than print a false 0.00.
            let conf = answer["confidence"]
                .as_f64()
                .map(|conf| format!(", conf {conf:.2}"))
                .unwrap_or_default();
            lines.push(match answer.get("score").and_then(Value::as_f64) {
                Some(score) => {
                    format!("{id}: {score:.2} (top {top} at {top_p:.2}{conf})")
                }
                None => format!("{id}: {top} ({top_p:.2}{conf})"),
            });
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report() -> DecideReport {
        let answers = json!({
            "route": {"probabilities": {"parser": 0.8, "docs": 0.2}, "top": "parser", "confidence": 0.6},
            "severity": {"probabilities": {"0": 0.25, "1": 0.5, "2": 0.25}, "top": "1", "confidence": 0.25, "score": 1.0},
            "is_bug": {"type": "noul", "probabilities": {"true": 0.96, "false": 0.04}, "top": "true", "confidence": null}
        });
        DecideReport(DecideResponse {
            answers: answers.as_object().unwrap().clone(),
        })
    }

    #[test]
    fn decide_report_renders_each_format() {
        let text = output::render(&report(), Format::Text).unwrap();
        assert_eq!(
            text,
            "route: parser (0.80, conf 0.60)\nseverity: 1.00 (top 1 at 0.50, conf 0.25)\nis_bug: true (0.96)"
        );
        let json: Value =
            serde_json::from_str(&output::render(&report(), Format::Json).unwrap())
                .unwrap();
        assert_eq!(json["answers"]["route"]["top"], "parser");
        let toon = output::render(&report(), Format::Toon).unwrap();
        assert!(toon.contains("route"), "{toon}");
    }

    #[test]
    fn usd_keeps_the_precision_of_a_single_decision() {
        assert_eq!(usd(0.0000315), "$0.0000315");
        assert_eq!(usd(0.00001575), "$0.00001575");
        assert_eq!(usd(0.0), "$0.00");
        assert_eq!(usd(0.001), "$0.001");
        assert_eq!(usd(1.0), "$1.00");
    }

    #[test]
    fn requests_need_state_and_questions() {
        assert!(parse_request(r#"{"state":"x","questions":{}}"#).is_ok());
        for bad in [
            "nope",
            r#"{"questions":{}}"#,
            r#"{"state":"x","questions":[]}"#,
        ] {
            assert!(matches!(parse_request(bad), Err(Error::Usage(_))), "{bad}");
        }
    }
}

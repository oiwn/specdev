//! Commands served by `specdev-server`, plus `service start|stop|restart`,
//! which run, stop, and restart it. Nothing else starts the server: when it
//! isn't running, the other commands fail with the command that starts it.

mod client;
mod transfer;

use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use specdev_api::routes::{
    self, DecideRequest, DecideResponse, Decider, Health, Status, StoreHealth,
};
use specdev_api::trust::Project;

use crate::Error;
use crate::output::{self, Format, Palette, Report};
pub use client::Client;
pub use transfer::{export, import};

/// The server binary's name; see `server_binary` for where it is found.
const SERVER_BIN: &str = "specdev-server";

/// The server's log under `~/.specdev/` when started by `service start`.
const SERVER_LOG: &str = "logs/server.log";

/// How long `start` waits for the socket and `stop` for it to go away.
const LIFECYCLE_TIMEOUT: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(50);

/// How long `specdev status` waits for the server's answer.
const PRESENCE_TIMEOUT: Duration = Duration::from_millis(300);

/// Health and status include a remote store probe; the server bounds that
/// probe at 10 s, so give its reply a little room to arrive.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(15);
const STATUS_TIMEOUT: Duration = Duration::from_secs(15);

/// The line `service status` and `service health` print when the running
/// server is older than its binary on disk.
const STALE_LINE: &str =
    "specdev-server was reinstalled after it started; run specdev service restart";

/// The states of a `service restart` report.
const RESTARTED: &str = "restarted";
const STARTED: &str = "started";

/// `specdev service start`: run `specdev-server serve` in the background,
/// detached from this terminal, and wait until it answers.
pub fn start(format: Format) -> Result<(), Error> {
    let client = Client::from_env()?;
    let log = specdev_api::paths::home().join(SERVER_LOG);
    let state = if spawn_server(&client, &log)? {
        STARTED
    } else {
        "already running"
    };
    let status: Status = client.get(routes::STATUS)?;
    output::emit(&lifecycle(state, &client, status, &log), format)
}

/// Run `specdev-server serve` in the background, detached from this
/// terminal, and wait until it answers. A server that is already running is
/// left alone and nothing is started: then this returns `false`.
fn spawn_server(client: &Client, log: &Path) -> Result<bool, Error> {
    if client.is_running() {
        return Ok(false);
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
        .open(log)?;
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
                log_tail(log)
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
    Ok(true)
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
    let state = if stop_server(&client)? {
        "stopped"
    } else {
        "not running"
    };
    output::emit(&StopReport { state, socket }, format)
}

/// Ask the server to shut down and wait until its socket is gone. With no
/// server running nothing is asked and this returns `false`.
fn stop_server(client: &Client) -> Result<bool, Error> {
    if !client.is_running() {
        return Ok(false);
    }
    let _: routes::Shutdown = client.post(routes::SHUTDOWN, &Value::Null)?;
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
    Ok(true)
}

/// `specdev service restart`: stop the running server as `stop` does, then
/// start one as `start` does. A reinstalled binary takes the place of the
/// old build a running server keeps only this way. With no server running it
/// just starts one and says so.
pub fn restart(format: Format) -> Result<(), Error> {
    let client = Client::from_env()?;
    let log = specdev_api::paths::home().join(SERVER_LOG);
    let was_running = stop_server(&client)?;
    spawn_server(&client, &log)?;
    let status: Status = client.get(routes::STATUS)?;
    let state = if was_running { RESTARTED } else { STARTED };
    output::emit(
        &RestartReport(lifecycle(state, &client, status, &log)),
        format,
    )
}

/// What `service restart` reports: a start's fields, with a state that says
/// whether a running server was stopped first.
#[derive(Serialize)]
#[serde(transparent)]
struct RestartReport(StartReport);

impl Report for RestartReport {
    fn text(&self) -> String {
        let happened = match self.0.state {
            RESTARTED => format!("{} restarted", self.0.version),
            _ => format!("was not running; {} started", self.0.version),
        };
        format!(
            "{SERVER_BIN} {happened} on {} (decider {} on {})\nlog: {}",
            self.0.socket, self.0.model, self.0.device, self.0.log
        )
    }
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
        .get::<Status>(routes::STATUS)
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
    let socket = client.socket().display().to_string();
    let status: Status = client.with_timeout(STATUS_TIMEOUT).get(routes::STATUS)?;
    output::emit(&StatusReport { socket, status }, format)
}

/// `specdev service health`: one line per component, with a non-zero exit
/// when the server or store is unavailable. A missing server is still a
/// report (and works with `--format json`), not an error printed twice.
pub fn health(format: Format) -> Result<(), Error> {
    let report = match Client::from_env() {
        Ok(client) => match client
            .with_timeout(HEALTH_TIMEOUT)
            .get::<Health>(routes::HEALTH)
        {
            Ok(health) => HealthReport::up(health),
            Err(error) => HealthReport::down(error.to_string()),
        },
        Err(error) => HealthReport::down(error.to_string()),
    };
    output::emit(&report, format)?;
    if report.healthy() {
        Ok(())
    } else {
        Err(Error::Unhealthy)
    }
}

#[derive(Serialize)]
struct HealthReport {
    server: ServerHealth,
    #[serde(skip_serializing_if = "Option::is_none")]
    store: Option<StoreHealth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    decider: Option<Decider>,
}

#[derive(Serialize)]
struct ServerHealth {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    uptime_s: Option<u64>,
    /// The running server is older than its binary on disk. Left out when
    /// false, as on the wire.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl HealthReport {
    fn up(health: Health) -> Self {
        Self {
            server: ServerHealth {
                state: "up",
                version: Some(health.version),
                uptime_s: Some(health.uptime_s),
                stale: health.stale,
                error: None,
            },
            store: Some(health.store),
            decider: Some(health.decider),
        }
    }

    fn down(error: String) -> Self {
        Self {
            server: ServerHealth {
                state: "down",
                version: None,
                uptime_s: None,
                stale: false,
                error: Some(one_line(&error)),
            },
            store: None,
            decider: None,
        }
    }

    fn healthy(&self) -> bool {
        self.server.state == "up"
            && matches!(self.store, Some(StoreHealth::Connected { .. }))
    }
}

const ROW_LABEL_WIDTH: usize = 7;
const DECIDER_WARN_MS: f64 = 1_500.0;
const DECIDER_CRITICAL_MS: f64 = 5_000.0;
const STORE_WARN_MS: f64 = 50.0;
const STORE_CRITICAL_MS: f64 = 250.0;

impl Report for HealthReport {
    fn text(&self) -> String {
        self.render_text(&Palette::detect())
    }
}

impl HealthReport {
    fn render_text(&self, palette: &Palette) -> String {
        let mut lines = Vec::new();
        if self.server.state == "up" {
            lines.push(format!(
                "{} · {} · {}",
                palette.bold(&format!(
                    "{SERVER_BIN} {}",
                    self.server.version.as_deref().unwrap_or("?")
                )),
                palette.green("up"),
                palette.dim(&format!(
                    "uptime {} s",
                    self.server.uptime_s.unwrap_or(0)
                ))
            ));
        } else {
            let error =
                one_line(self.server.error.as_deref().unwrap_or("unknown error"));
            let state = if error.contains("specdev-server is not running") {
                "not running"
            } else {
                "not answering"
            };
            lines.push(format!(
                "{} · {} · {}",
                palette.bold(SERVER_BIN),
                palette.red(state),
                palette.red(&error)
            ));
        }
        if let Some(store) = &self.store {
            lines.push(row(palette, "store", &store_health_text(palette, store)));
        }
        if let Some(decider) = &self.decider {
            lines.push(row(palette, "decider", &decider_text(palette, decider)));
        }
        if self.server.stale {
            lines.push(palette.yellow(STALE_LINE));
        }
        lines.join("\n")
    }
}

#[derive(Serialize)]
struct StatusReport {
    socket: String,
    #[serde(flatten)]
    status: Status,
}

impl Report for StatusReport {
    fn text(&self) -> String {
        self.render_text(&Palette::detect())
    }
}

impl StatusReport {
    fn render_text(&self, palette: &Palette) -> String {
        let Status {
            version,
            model,
            decider,
            queue,
            project,
            project_error,
            cache,
            store,
            store_health,
            stale,
        } = &self.status;
        let mut lines = vec![format!(
            "{} · {}",
            palette.bold(&format!("{SERVER_BIN} {version}")),
            palette.dim(&self.socket)
        )];
        let decider = match decider {
            Some(decider) => decider_text(palette, decider),
            // Pre-0.3 servers report only the local-model shape.
            None => model_text(palette, model),
        };
        lines.push(row(palette, "decider", &decider));
        if let Some(store) =
            store_text(palette, store_health.as_ref(), store.as_ref())
        {
            lines.push(row(palette, "store", &store));
        }
        let waiting = format!("{} waiting of {}", queue.waiting, queue.capacity);
        let waiting = if queue.waiting > 0 {
            palette.yellow(&waiting)
        } else {
            waiting
        };
        lines.push(row(
            palette,
            "queue",
            &format!("{waiting} · deadline {} s", queue.timeout_s),
        ));
        lines.push(row(
            palette,
            "project",
            &project_text(palette, project.as_ref(), project_error.as_deref()),
        ));
        if let Some(cache) = cache {
            lines.push(row(
                palette,
                "cache",
                &[
                    count(cache.projects, "project"),
                    count(cache.files, "file"),
                    count(cache.functions, "function"),
                ]
                .join(" · "),
            ));
        }
        if *stale {
            lines.push(palette.yellow(STALE_LINE));
        }
        lines.join("\n")
    }
}

fn row(palette: &Palette, label: &str, body: &str) -> String {
    let label = format!("{label:<width$}", width = ROW_LABEL_WIDTH);
    format!("{}  {body}", palette.dim(&label))
}

fn latency(palette: &Palette, ms: f64, warn_ms: f64, critical_ms: f64) -> String {
    let text = format!("{ms:.0} ms");
    if ms < warn_ms {
        palette.green(&text)
    } else if ms < critical_ms {
        palette.yellow(&text)
    } else {
        palette.red(&text)
    }
}

fn decider_text(palette: &Palette, decider: &Decider) -> String {
    let state = if !decider.configured {
        palette.yellow("unconfigured")
    } else if decider.active {
        palette.yellow("busy")
    } else {
        palette.green("ready")
    };
    let mut parts = vec![palette.cyan(&decider.model), state];
    if !decider.configured {
        parts.push(palette.dim("set OPENROUTER_API_KEY"));
    }
    if decider.calls > 0 {
        parts.push(palette.dim(&count(decider.calls, "call")));
        parts.push(format!(
            "last {}",
            latency(
                palette,
                decider.last_ms,
                DECIDER_WARN_MS,
                DECIDER_CRITICAL_MS
            )
        ));
        parts.push(format!(
            "avg {}",
            latency(
                palette,
                decider.avg_ms,
                DECIDER_WARN_MS,
                DECIDER_CRITICAL_MS
            )
        ));
        parts.push(palette.dim(&format!("{} total", usd(decider.total_cost_usd))));
    }
    if let Some(error) = &decider.error {
        parts.push(palette.red("error"));
        parts.push(palette.red(&one_line(error)));
    }
    parts.join(" · ")
}

fn model_text(palette: &Palette, model: &routes::Model) -> String {
    let state = match model.state.as_str() {
        "ready" => palette.green("ready"),
        "failed" | "error" => palette.red(&model.state),
        "absent" | "loading" => palette.yellow(&model.state),
        _ => palette.cyan(&model.state),
    };
    let mut parts = vec![palette.cyan(&model.device), state];
    if model.loads > 0 {
        parts.push(palette.dim(&count(model.loads as u64, "load")));
        parts.push(format!(
            "loaded in {}",
            latency(palette, model.load_ms, DECIDER_WARN_MS, DECIDER_CRITICAL_MS)
        ));
        parts.push(format!(
            "last inference {}",
            latency(
                palette,
                model.inference_ms,
                DECIDER_WARN_MS,
                DECIDER_CRITICAL_MS,
            )
        ));
    }
    if model.active {
        parts.push(palette.yellow("busy"));
    }
    if let Some(error) = &model.error {
        parts.push(palette.red("error"));
        parts.push(palette.red(&one_line(error)));
    }
    parts.join(" · ")
}

fn store_text(
    palette: &Palette,
    health: Option<&StoreHealth>,
    identity: Option<&routes::StoreIdentity>,
) -> Option<String> {
    match health {
        Some(health) => Some(store_health_text(palette, health)),
        None => identity.map(|identity| {
            format!(
                "{} · {}",
                palette.cyan("configured"),
                palette.dim(&store_location(
                    &identity.endpoint,
                    &identity.namespace,
                    &identity.database,
                ))
            )
        }),
    }
}

fn store_health_text(palette: &Palette, health: &StoreHealth) -> String {
    match health {
        StoreHealth::Connected {
            endpoint,
            namespace,
            database,
            version,
            round_trip_ms,
            ..
        } => [
            palette.green("connected"),
            palette.cyan(&format!("SurrealDB {version}")),
            latency(palette, *round_trip_ms, STORE_WARN_MS, STORE_CRITICAL_MS),
            palette.dim(&store_location(endpoint, namespace, database)),
        ]
        .join(" · "),
        StoreHealth::Unconfigured => {
            format!(
                "{} · {}",
                palette.yellow("unconfigured"),
                palette.dim("set SURREALDB_* in .env")
            )
        }
        StoreHealth::Error { message } => format!(
            "{} · {}",
            palette.red("error"),
            palette.red(&one_line(message))
        ),
    }
}

fn project_text(
    palette: &Palette,
    project: Option<&Project>,
    project_error: Option<&str>,
) -> String {
    match (project, project_error) {
        (Some(project), _) => format!(
            "{} · {} · id {}",
            palette.cyan(&project.name),
            palette.dim(&project.root.display().to_string()),
            palette.dim(&project.id)
        ),
        (None, Some(error)) => {
            // Do not redisplay the root list even when talking to an older
            // server whose error still included it.
            let error = error
                .split_once(" (trusted roots:")
                .map_or(error, |(message, _)| message);
            let error = one_line(error);
            if let Some(path) =
                error.strip_prefix("not trusted: run `specdev init` in ")
            {
                format!(
                    "{} · {}, {}",
                    palette.yellow("none"),
                    palette.yellow("not trusted"),
                    palette.dim(&format!("run specdev init in {path}"))
                )
            } else if error.starts_with("not in a project: ") {
                format!(
                    "{} · {}",
                    palette.yellow("none"),
                    palette.dim("not in a project")
                )
            } else {
                format!("{} · {}", palette.yellow("none"), palette.red(&error))
            }
        }
        (None, None) => palette.yellow("none"),
    }
}

fn store_location(endpoint: &str, namespace: &str, database: &str) -> String {
    format!("{endpoint} · namespace {namespace} · database {database}")
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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
        Client::from_env()?.post(routes::DECIDE, &request)?;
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

    fn decider(configured: bool) -> Decider {
        Decider {
            model: "typesafe/jev-1.14".into(),
            configured,
            active: false,
            calls: 0,
            last_ms: 0.0,
            avg_ms: 0.0,
            last_cost_usd: 0.0,
            total_cost_usd: 0.0,
            error: None,
        }
    }

    fn health_report(store: StoreHealth) -> HealthReport {
        health_report_with_decider(store, true)
    }

    fn connected_store() -> StoreHealth {
        StoreHealth::Connected {
            endpoint: "ws://db.example.net:8000".into(),
            namespace: "specdev".into(),
            database: "tasks".into(),
            auth_level: specdev_api::routes::StoreAuthLevel::Root,
            version: "4.0.1".into(),
            round_trip_ms: 42.25,
        }
    }

    fn health(stale: bool) -> Health {
        Health {
            version: "0.3.0".into(),
            uptime_s: 12,
            store: connected_store(),
            decider: decider(true),
            stale,
        }
    }

    fn health_report_with_decider(
        store: StoreHealth,
        configured: bool,
    ) -> HealthReport {
        HealthReport::up(Health {
            version: "0.3.0".into(),
            uptime_s: 12,
            store,
            decider: decider(configured),
            stale: false,
        })
    }

    /// A stale server adds the restart line to health and to status, last,
    /// and the JSON carries the field only then.
    #[test]
    fn a_stale_server_adds_the_restart_line_and_the_field() {
        let palette = Palette { color: false };
        let fresh = HealthReport::up(health(false));
        let stale = HealthReport::up(health(true));
        assert_eq!(
            stale.render_text(&palette),
            format!("{}\n{STALE_LINE}", fresh.render_text(&palette))
        );
        assert!(stale.healthy(), "stale is a warning, not a failure");
        let fresh_json = serde_json::to_value(&fresh).unwrap();
        let stale_json = serde_json::to_value(&stale).unwrap();
        assert!(fresh_json["server"].get("stale").is_none(), "{fresh_json}");
        assert_eq!(stale_json["server"]["stale"], true);

        let mut report = status_report();
        let fresh = report.render_text(&palette);
        assert!(!fresh.contains("reinstalled"), "{fresh}");
        assert!(
            serde_json::to_value(&report)
                .unwrap()
                .get("stale")
                .is_none()
        );
        report.status.stale = true;
        assert_eq!(
            report.render_text(&palette),
            format!("{fresh}\n{STALE_LINE}")
        );
        assert_eq!(serde_json::to_value(&report).unwrap()["stale"], true);
        // A warning, in the warning color.
        let color = Palette { color: true };
        assert!(
            report
                .render_text(&color)
                .contains(&color.yellow(STALE_LINE))
        );
    }

    #[test]
    fn restart_report_says_whether_a_server_was_stopped_first() {
        let report = |state: &'static str| {
            RestartReport(StartReport {
                state,
                version: "0.3.0".into(),
                device: "openrouter".into(),
                model: "absent".into(),
                socket: "/tmp/specdev-server.sock".into(),
                log: "/tmp/specdev-home/logs/server.log".into(),
            })
        };
        assert_eq!(
            report(RESTARTED).text(),
            "specdev-server 0.3.0 restarted on /tmp/specdev-server.sock (decider absent on openrouter)\nlog: /tmp/specdev-home/logs/server.log"
        );
        assert_eq!(
            report(STARTED).text(),
            "specdev-server was not running; 0.3.0 started on /tmp/specdev-server.sock (decider absent on openrouter)\nlog: /tmp/specdev-home/logs/server.log"
        );
        for state in [RESTARTED, STARTED] {
            let json: Value = serde_json::from_str(
                &output::render(&report(state), Format::Json).unwrap(),
            )
            .unwrap();
            assert_eq!(
                (json["state"].as_str(), json["version"].as_str()),
                (Some(state), Some("0.3.0"))
            );
        }
    }

    #[test]
    fn health_renders_one_line_per_component() {
        let palette = Palette { color: false };
        let connected = health_report(StoreHealth::Connected {
            endpoint: "ws://db.example.net:8000".into(),
            namespace: "specdev".into(),
            database: "tasks".into(),
            auth_level: specdev_api::routes::StoreAuthLevel::Root,
            version: "4.0.1".into(),
            round_trip_ms: 42.25,
        });
        assert_eq!(
            connected.render_text(&palette),
            "specdev-server 0.3.0 · up · uptime 12 s\nstore    connected · SurrealDB 4.0.1 · 42 ms · ws://db.example.net:8000 · namespace specdev · database tasks\ndecider  typesafe/jev-1.14 · ready"
        );
        assert!(connected.healthy());

        let unconfigured = health_report(StoreHealth::Unconfigured);
        assert_eq!(
            unconfigured.render_text(&palette),
            "specdev-server 0.3.0 · up · uptime 12 s\nstore    unconfigured · set SURREALDB_* in .env\ndecider  typesafe/jev-1.14 · ready"
        );
        assert!(!unconfigured.healthy());

        let failed = health_report(StoreHealth::Error {
            message: "connection\nrefused".into(),
        });
        assert_eq!(
            failed.render_text(&palette),
            "specdev-server 0.3.0 · up · uptime 12 s\nstore    error · connection refused\ndecider  typesafe/jev-1.14 · ready"
        );
        assert!(!failed.healthy());

        let no_decider = health_report_with_decider(
            StoreHealth::Connected {
                endpoint: "ws://db.example.net:8000".into(),
                namespace: "specdev".into(),
                database: "tasks".into(),
                auth_level: specdev_api::routes::StoreAuthLevel::Root,
                version: "4.0.1".into(),
                round_trip_ms: 42.25,
            },
            false,
        );
        assert!(no_decider.render_text(&palette).ends_with(
            "decider  typesafe/jev-1.14 · unconfigured · set OPENROUTER_API_KEY"
        ));
        assert!(no_decider.healthy());
    }

    #[test]
    fn missing_server_is_one_line_and_unhealthy() {
        let report = HealthReport::down(
            "specdev-server is not running (no server at /tmp/s.sock);\nstart it with `specdev service start`".into(),
        );
        assert_eq!(
            report.render_text(&Palette { color: false }),
            "specdev-server · not running · specdev-server is not running (no server at /tmp/s.sock); start it with `specdev service start`"
        );
        assert!(!report.healthy());
    }

    fn status_report() -> StatusReport {
        let mut decider = decider(true);
        decider.calls = 2;
        decider.last_ms = 812.0;
        decider.avg_ms = 640.0;
        decider.total_cost_usd = 0.001;
        StatusReport {
            socket: "/tmp/specdev-server.sock".into(),
            status: Status {
                version: "0.3.0".into(),
                model: routes::Model {
                    state: "ready".into(),
                    device: "openrouter".into(),
                    active: false,
                    loads: 0,
                    load_ms: 0.0,
                    queue_wait_ms: 0.0,
                    inference_ms: decider.last_ms,
                    error: None,
                },
                decider: Some(decider),
                queue: routes::Queue {
                    waiting: 0,
                    capacity: 8,
                    timeout_s: 30,
                },
                project: Some(Project {
                    id: "proj".into(),
                    name: "proj".into(),
                    root: "/x/proj".into(),
                }),
                project_error: None,
                cache: Some(routes::Cache {
                    projects: 1,
                    files: 2,
                    functions: 3,
                    parses: 0,
                }),
                store: Some(routes::StoreIdentity {
                    endpoint: "ws://db.example.net:8000".into(),
                    namespace: "specdev".into(),
                    database: "tasks".into(),
                    auth_level: routes::StoreAuthLevel::Root,
                }),
                store_health: Some(StoreHealth::Connected {
                    endpoint: "ws://db.example.net:8000".into(),
                    namespace: "specdev".into(),
                    database: "tasks".into(),
                    auth_level: routes::StoreAuthLevel::Root,
                    version: "4.0.1".into(),
                    round_trip_ms: 12.4,
                }),
                stale: false,
            },
        }
    }

    #[test]
    fn status_renders_aligned_rows_and_latencies_without_color() {
        let report = status_report();
        assert_eq!(
            report.render_text(&Palette { color: false }),
            "specdev-server 0.3.0 · /tmp/specdev-server.sock\ndecider  typesafe/jev-1.14 · ready · 2 calls · last 812 ms · avg 640 ms · $0.001 total\nstore    connected · SurrealDB 4.0.1 · 12 ms · ws://db.example.net:8000 · namespace specdev · database tasks\nqueue    0 waiting of 8 · deadline 30 s\nproject  proj · /x/proj · id proj\ncache    1 project · 2 files · 3 functions"
        );
        let json = serde_json::to_value(report).unwrap();
        assert_eq!(json["decider"]["avg_ms"], 640.0);
        assert_eq!(json["store_health"]["state"], "connected");
        assert!(json["store"].is_object());
    }

    #[test]
    fn status_never_redisplays_trusted_roots() {
        let mut report = status_report();
        report.status.project = None;
        report.status.project_error = Some(
            "not trusted: run `specdev init` in /private/project (trusted roots: /secret/a, /secret/b)".into(),
        );
        let text = report.render_text(&Palette { color: false });
        assert!(
            text.contains(
                "project  none · not trusted, run specdev init in /private/project"
            ),
            "{text}"
        );
        assert!(!text.contains("trusted roots"), "{text}");
        assert!(!text.contains("/secret"), "{text}");
    }

    #[test]
    fn project_row_renders_a_trusted_project_without_color() {
        let palette = Palette { color: false };
        let project = Project {
            id: "proj".into(),
            name: "proj".into(),
            root: "/x/proj".into(),
        };
        assert_eq!(
            row(
                &palette,
                "project",
                &project_text(&palette, Some(&project), None)
            ),
            "project  proj · /x/proj · id proj"
        );
    }

    #[test]
    fn project_row_renders_an_untrusted_git_root_without_color() {
        let palette = Palette { color: false };
        let error = specdev_api::trust::IdentityError::NotTrusted {
            path: "/private/project".into(),
        }
        .to_string();
        assert_eq!(
            row(
                &palette,
                "project",
                &project_text(&palette, None, Some(&error)),
            ),
            "project  none · not trusted, run specdev init in /private/project"
        );
    }

    #[test]
    fn project_row_renders_outside_a_project_without_color() {
        let palette = Palette { color: false };
        let error = specdev_api::trust::IdentityError::NotProject {
            path: "/Users/alexch".into(),
        }
        .to_string();
        assert_eq!(
            row(
                &palette,
                "project",
                &project_text(&palette, None, Some(&error)),
            ),
            "project  none · not in a project"
        );
    }

    #[test]
    fn status_omits_decider_latency_before_any_calls() {
        let mut report = status_report();
        report.status.decider = Some(decider(false));
        let text = report.render_text(&Palette { color: false });
        assert!(
            text.contains(
                "decider  typesafe/jev-1.14 · unconfigured · set OPENROUTER_API_KEY"
            ),
            "{text}"
        );
        assert!(!text.contains("last "), "{text}");
        assert!(!text.contains("avg "), "{text}");
    }

    #[test]
    fn latency_colors_follow_component_thresholds() {
        let palette = Palette { color: true };
        assert_eq!(
            latency(&palette, 49.9, STORE_WARN_MS, STORE_CRITICAL_MS),
            "\x1b[32m50 ms\x1b[0m"
        );
        assert_eq!(
            latency(&palette, 50.0, STORE_WARN_MS, STORE_CRITICAL_MS),
            "\x1b[33m50 ms\x1b[0m"
        );
        assert_eq!(
            latency(&palette, 249.9, STORE_WARN_MS, STORE_CRITICAL_MS),
            "\x1b[33m250 ms\x1b[0m"
        );
        assert_eq!(
            latency(&palette, 250.0, STORE_WARN_MS, STORE_CRITICAL_MS),
            "\x1b[31m250 ms\x1b[0m"
        );
        assert_eq!(
            latency(&palette, 1_499.0, DECIDER_WARN_MS, DECIDER_CRITICAL_MS),
            "\x1b[32m1499 ms\x1b[0m"
        );
        assert_eq!(
            latency(&palette, 1_500.0, DECIDER_WARN_MS, DECIDER_CRITICAL_MS),
            "\x1b[33m1500 ms\x1b[0m"
        );
        assert_eq!(
            latency(&palette, 4_999.0, DECIDER_WARN_MS, DECIDER_CRITICAL_MS),
            "\x1b[33m4999 ms\x1b[0m"
        );
        assert_eq!(
            latency(&palette, 5_000.0, DECIDER_WARN_MS, DECIDER_CRITICAL_MS),
            "\x1b[31m5000 ms\x1b[0m"
        );
    }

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

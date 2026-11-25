//! `specdev issue`: tasks stored by `specdev-server`. Output stays compact:
//! one line per task or event, one line on a write, and only the requested
//! fields when `show --field` is used. JSON and TOON keep the server's records.

// Consumed by the TUI task browser; kept here beside the issue client calls.
#[allow(dead_code)]
pub(crate) mod cache;

use std::fmt;
use std::io::{IsTerminal, Read};
use std::str::FromStr;

use clap::{Args, Subcommand};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use specdev_api::task::{
    CommentRequest, EventKind, Kind, LinkKind, LinkRequest, ListQuery, MAX_COMMENT,
    MoveRequest, NewTask, Priority, Risk, SetRequest, Stage, Status, Task,
    TaskEvent, TaskEvents, TaskList, TaskPatch, TaskView,
};
use specdev_api::v1;

use crate::Error;
use crate::output::{self, Format, Report};
use crate::service::Client;

/// `--as <name>`: the caller's name; `SPECDEV_AGENT`, else `operator`.
#[derive(Args, Debug, Clone, PartialEq)]
pub struct As {
    /// The agent's name ([a-z0-9-]{1,32}); default: SPECDEV_AGENT or operator
    #[arg(long = "as", global = true, value_name = "NAME")]
    pub name: Option<String>,
}

#[derive(Subcommand, Debug, PartialEq)]
pub enum IssueCommands {
    /// Create a task; prints `<id> created: <title>`
    New {
        /// What needs doing
        title: String,
        /// What kind of work this is
        #[arg(long, value_parser = parse_enum::<Kind>)]
        kind: Kind,
        /// Scheduling priority
        #[arg(long, default_value_t = Priority::P2, value_parser = parse_enum::<Priority>)]
        priority: Priority,
        /// How much care the changes require
        #[arg(long, default_value_t = Risk::Safe, value_parser = parse_enum::<Risk>)]
        risk: Risk,
        /// Label to attach; repeat for several
        #[arg(long = "label", action = clap::ArgAction::Append, value_name = "LABEL")]
        labels: Vec<String>,
        /// Parent task's id
        #[arg(long)]
        parent: Option<String>,
        /// Where the task came from, such as a spec path or issue reference
        #[arg(long)]
        source: Option<String>,
        /// Project-relative path the task may change; repeat for several
        #[arg(long, action = clap::ArgAction::Append, value_name = "PATH")]
        scope: Vec<String>,
        /// The outcome the task should achieve
        #[arg(long, allow_hyphen_values = true)]
        goal: Option<String>,
        /// How to do the work
        #[arg(long, allow_hyphen_values = true)]
        plan: Option<String>,
        /// How to know the task is done
        #[arg(long, allow_hyphen_values = true)]
        acceptance: Option<String>,
    },
    /// Print a task, or just the values named by --field
    Show {
        /// The task id
        id: String,
        /// Print only this task field; repeat for several
        #[arg(long, action = clap::ArgAction::Append, value_name = "NAME")]
        field: Vec<String>,
    },
    /// List matching tasks, one line each
    List {
        /// Only tasks in this status
        #[arg(long, value_parser = parse_enum::<Status>)]
        status: Option<Status>,
        /// Only tasks of this kind
        #[arg(long, value_parser = parse_enum::<Kind>)]
        kind: Option<Kind>,
        /// Only tasks at this priority
        #[arg(long, value_parser = parse_enum::<Priority>)]
        priority: Option<Priority>,
        /// Only tasks with this label
        #[arg(long)]
        label: Option<String>,
        /// Only tasks assigned to this agent
        #[arg(long)]
        assignee: Option<String>,
    },
    /// Patch the given fields if the version is current
    Set {
        /// The task id
        id: String,
        /// Version the caller read
        #[arg(long)]
        version: u64,
        /// New title
        #[arg(long)]
        title: Option<String>,
        /// New kind
        #[arg(long, value_parser = parse_enum::<Kind>)]
        kind: Option<Kind>,
        /// New priority
        #[arg(long, value_parser = parse_enum::<Priority>)]
        priority: Option<Priority>,
        /// New risk
        #[arg(long, value_parser = parse_enum::<Risk>)]
        risk: Option<Risk>,
        /// Replacement label; repeat for several
        #[arg(long = "label", action = clap::ArgAction::Append, value_name = "LABEL")]
        labels: Vec<String>,
        /// New assignee
        #[arg(long)]
        assignee: Option<String>,
        /// New parent task's id
        #[arg(long)]
        parent: Option<String>,
        /// New source
        #[arg(long)]
        source: Option<String>,
        /// Replacement project-relative path; repeat for several
        #[arg(long, action = clap::ArgAction::Append, value_name = "PATH")]
        scope: Vec<String>,
        /// New outcome
        #[arg(long, allow_hyphen_values = true)]
        goal: Option<String>,
        /// New plan
        #[arg(long, allow_hyphen_values = true)]
        plan: Option<String>,
        /// New acceptance criteria
        #[arg(long, allow_hyphen_values = true)]
        acceptance: Option<String>,
        /// New review
        #[arg(long, allow_hyphen_values = true)]
        review: Option<String>,
        /// New closing summary
        #[arg(long, allow_hyphen_values = true)]
        summary: Option<String>,
    },
    /// Move to a status, optionally followed by /stage
    Move {
        /// The task id
        id: String,
        /// Target, such as in-progress/implement
        to: String,
        /// Version the caller read
        #[arg(long)]
        version: u64,
    },
    /// Append a comment-like event; body comes from --body or stdin
    Comment {
        /// The task id
        id: String,
        /// Comment kind
        #[arg(long, value_parser = parse_comment_kind, default_value_t = EventKind::Comment)]
        kind: EventKind,
        /// Comment body; stdin when omitted (trailing whitespace dropped)
        #[arg(long, allow_hyphen_values = true)]
        body: Option<String>,
    },
    /// Add or remove a directed link if the version is current
    Link {
        /// The task id
        id: String,
        /// Relationship kind
        #[arg(value_parser = parse_enum::<LinkKind>)]
        kind: LinkKind,
        /// The other task's id
        to: String,
        /// Version the caller read
        #[arg(long)]
        version: u64,
        /// Remove the relationship instead of adding it
        #[arg(long)]
        remove: bool,
    },
    /// Print the task's history, one line per event
    Log {
        /// The task id
        id: String,
    },
    /// Print a worker's brief, optionally limited to the last N comments
    Brief {
        /// The task id
        id: String,
        /// Only the last N comment-like events
        #[arg(long, value_name = "N")]
        last: Option<usize>,
    },
}

/// A parsed `status[/stage]` move target.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Destination {
    status: Status,
    stage: Option<Stage>,
}

impl FromStr for Destination {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (status, stage) = match value.split_once('/') {
            Some((status, stage)) => (status, Some(stage)),
            None => (value, None),
        };
        let status = status.parse::<Status>().map_err(|err| err.to_string())?;
        let stage = stage
            .map(|stage| stage.parse::<Stage>().map_err(|err| err.to_string()))
            .transpose()?;
        Ok(Self { status, stage })
    }
}

impl fmt::Display for Destination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.status.as_str())?;
        if let Some(stage) = self.stage {
            write!(f, "/{}", stage.as_str())?;
        }
        Ok(())
    }
}

/// Parse an API enum with its wire vocabulary and list of accepted values.
fn parse_enum<T>(value: &str) -> Result<T, String>
where
    T: FromStr,
    T::Err: fmt::Display,
{
    value.parse().map_err(|err: T::Err| err.to_string())
}

/// Comment kinds exclude the system-generated history entries.
fn parse_comment_kind(value: &str) -> Result<EventKind, String> {
    let kind = parse_enum::<EventKind>(value)?;
    if kind.is_comment() {
        Ok(kind)
    } else {
        Err(format!(
            "invalid task comment kind '{value}'; expected one of: comment, report, review, remark, approval"
        ))
    }
}

pub fn run(
    command: IssueCommands,
    explicit_name: Option<&str>,
    format: Format,
) -> Result<(), Error> {
    let client = Client::from_env()?.with_agent(agent_name(explicit_name)?);
    match command {
        IssueCommands::New {
            title,
            kind,
            priority,
            risk,
            labels,
            parent,
            source,
            scope,
            goal,
            plan,
            acceptance,
        } => {
            let request = NewTask {
                title,
                kind,
                priority,
                risk,
                labels,
                parent,
                source,
                scope,
                goal: goal.unwrap_or_default(),
                plan: plan.unwrap_or_default(),
                acceptance: acceptance.unwrap_or_default(),
            };
            let reply: Value = client.post(v1::TASKS, &request)?;
            output::emit(&CreatedReport::new(reply)?, format)
        }
        IssueCommands::Show { id, field } => {
            let path = v1::TASK.replace("{id}", &id);
            if field.is_empty() {
                let reply: Value = client.get(&path)?;
                output::emit(&ShowReport::new(reply)?, format)
            } else {
                let path = format!("{path}?fields={}", field.join(","));
                // A field projection need not contain every field of `Task`.
                let reply: Value = client.get(&path)?;
                output::emit(
                    &FieldsReport {
                        reply,
                        fields: field,
                    },
                    format,
                )
            }
        }
        IssueCommands::List {
            status,
            kind,
            priority,
            label,
            assignee,
        } => {
            let query = ListQuery {
                status,
                kind,
                priority,
                label,
                assignee,
                updated_since: None,
            };
            let reply: Value = client.get(&list_path(&query))?;
            output::emit(&ListReport::new(reply)?, format)
        }
        IssueCommands::Set {
            id,
            version,
            title,
            kind,
            priority,
            risk,
            labels,
            assignee,
            parent,
            source,
            scope,
            goal,
            plan,
            acceptance,
            review,
            summary,
        } => {
            let patch = TaskPatch {
                title,
                kind,
                priority,
                risk,
                labels: (!labels.is_empty()).then_some(labels),
                assignee,
                parent,
                source,
                scope: (!scope.is_empty()).then_some(scope),
                goal,
                plan,
                acceptance,
                review,
                summary,
            };
            let fields = patch_fields(&patch);
            if fields.is_empty() {
                return Err(Error::Usage(
                    "issue set needs at least one field: --title, --kind, --priority, --risk, --label, --assignee, --parent, --source, --scope, --goal, --plan, --acceptance, --review, or --summary".into(),
                ));
            }
            let request = SetRequest { version, patch };
            let reply: Value = client
                .post(&v1::TASK_SET.replace("{id}", &id), &request)
                .map_err(|err| conflict_error(err, &id, version))?;
            output::emit(&SetReport::new(reply, fields)?, format)
        }
        IssueCommands::Move { id, to, version } => {
            let to = to.parse::<Destination>().map_err(|err| {
                Error::Usage(format!("invalid move target: {err}"))
            })?;
            let request = MoveRequest {
                version,
                status: to.status,
                stage: to.stage,
            };
            let reply: Value = client
                .post(&v1::TASK_MOVE.replace("{id}", &id), &request)
                .map_err(|err| conflict_error(err, &id, version))?;
            output::emit(&MoveReport::new(reply, to)?, format)
        }
        IssueCommands::Comment { id, kind, body } => {
            let body = comment_body(body)?;
            let request = CommentRequest { kind, body };
            let reply: Value =
                client.post(&v1::TASK_COMMENT.replace("{id}", &id), &request)?;
            output::emit(&CommentReport::new(reply, id, kind), format)
        }
        IssueCommands::Link {
            id,
            kind,
            to,
            version,
            remove,
        } => {
            let request = LinkRequest {
                version,
                to: to.clone(),
                kind,
                remove,
            };
            let reply: Value = client
                .post(&v1::TASK_LINK.replace("{id}", &id), &request)
                .map_err(|err| conflict_error(err, &id, version))?;
            output::emit(&LinkReport::new(reply, id, to, kind, remove), format)
        }
        IssueCommands::Log { id } => {
            let reply: Value = client.get(&v1::TASK_EVENTS.replace("{id}", &id))?;
            output::emit(&EventsReport::new(reply)?, format)
        }
        IssueCommands::Brief { id, last } => {
            let view: TaskView = client.get(&v1::TASK.replace("{id}", &id))?;
            let history: TaskEvents =
                client.get(&v1::TASK_EVENTS.replace("{id}", &id))?;
            output::emit(&BriefReport::new(view, history, last), format)
        }
    }
}

/// The caller's name: `--as`, else `SPECDEV_AGENT`, else `operator`.
fn agent_name(explicit: Option<&str>) -> Result<String, Error> {
    let name = explicit
        .map(str::to_string)
        .or_else(|| {
            std::env::var("SPECDEV_AGENT")
                .ok()
                .filter(|name| !name.is_empty())
        })
        .unwrap_or_else(|| "operator".into());
    if !v1::valid_agent(&name) {
        return Err(Error::Usage(format!(
            "agent names match [a-z0-9-]{{1,32}}; {name:?} does not"
        )));
    }
    Ok(name)
}

/// `TASKS` with only the filters the caller supplied.
fn list_path(query: &ListQuery) -> String {
    let mut params = Vec::with_capacity(6);
    for (name, value) in [
        ("status", query.status.map(|value| value.to_string())),
        ("kind", query.kind.map(|value| value.to_string())),
        ("priority", query.priority.map(|value| value.to_string())),
        ("label", query.label.clone()),
        ("assignee", query.assignee.clone()),
        (
            "updated_since",
            query.updated_since.map(|value| value.to_string()),
        ),
    ] {
        if let Some(value) = value {
            params.push(format!("{name}={}", query_value(&value)));
        }
    }
    if params.is_empty() {
        v1::TASKS.into()
    } else {
        format!("{}?{}", v1::TASKS, params.join("&"))
    }
}

/// Percent-encode a query value, leaving only URL-unreserved bytes literal.
fn query_value(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(char::from(byte));
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// The fields a patch changes, in the order the command documents them.
fn patch_fields(patch: &TaskPatch) -> Vec<&'static str> {
    [
        ("title", patch.title.is_some()),
        ("kind", patch.kind.is_some()),
        ("priority", patch.priority.is_some()),
        ("risk", patch.risk.is_some()),
        ("labels", patch.labels.is_some()),
        ("assignee", patch.assignee.is_some()),
        ("parent", patch.parent.is_some()),
        ("source", patch.source.is_some()),
        ("scope", patch.scope.is_some()),
        ("goal", patch.goal.is_some()),
        ("plan", patch.plan.is_some()),
        ("acceptance", patch.acceptance.is_some()),
        ("review", patch.review.is_some()),
        ("summary", patch.summary.is_some()),
    ]
    .into_iter()
    .filter_map(|(name, changed)| changed.then_some(name))
    .collect()
}

/// `msg send`'s stdin behavior, with the task comment's own limit. Explicit
/// bodies stay byte-for-byte; stdin loses only its trailing whitespace.
fn comment_body(explicit: Option<String>) -> Result<String, Error> {
    let body = if let Some(body) = explicit {
        body
    } else {
        if std::io::stdin().is_terminal() {
            return Err(Error::Usage(
                "pass the comment body with --body, or pipe it on stdin".into(),
            ));
        }
        let mut body = String::new();
        std::io::stdin().read_to_string(&mut body)?;
        crate::calllog::record_stdin(&body);
        body.trim_end().to_string()
    };
    if body.trim().is_empty() {
        return Err(Error::Usage("comment body must not be empty".into()));
    }
    let chars = body.chars().count();
    if chars > MAX_COMMENT {
        return Err(Error::Usage(format!(
            "comment body is {chars} characters; the maximum is {MAX_COMMENT}"
        )));
    }
    Ok(body)
}

/// The shared client keeps an HTTP error's code at the end of its message.
/// Turn a 409 into the one-line recovery instruction, retaining the current
/// version named by the server rather than guessing it from the request.
fn conflict_error(error: Error, id: &str, version: u64) -> Error {
    let Error::Service(message) = &error else {
        return error;
    };
    let Some(message) = message
        .strip_prefix("specdev-server: ")
        .and_then(|message| message.strip_suffix(" (conflict)"))
    else {
        return error;
    };
    let Some(current) = current_version(message) else {
        return error;
    };
    Error::Service(format!(
        "{CONFLICT_PREFIX}{id}: stale version {version}, current is {current}; re-read with issue show"
    ))
}

const CONFLICT_PREFIX: &str = "issue-conflict: ";

/// `main` prints this already-formatted line without its usual error prefix.
pub(crate) fn conflict_line(error: &Error) -> Option<&str> {
    match error {
        Error::Service(message) => message.strip_prefix(CONFLICT_PREFIX),
        _ => None,
    }
}

fn current_version(message: &str) -> Option<u64> {
    for marker in ["current is ", "current version ", "at version "] {
        if let Some(version) = version_after(message, marker) {
            return Some(version);
        }
    }
    // The API contract says the message names the current version. This last
    // form covers a terse server that simply says "version 5".
    version_after(message, "version ")
}

fn version_after(message: &str, marker: &str) -> Option<u64> {
    let tail = message.rsplit_once(marker)?.1.trim_start();
    let digits: String =
        tail.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// `new`: `<id> created: <title>`.
#[derive(Serialize)]
struct CreatedReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    task: Task,
}

impl CreatedReport {
    fn new(reply: Value) -> Result<Self, Error> {
        let task = decode(&reply)?;
        Ok(Self { reply, task })
    }
}

impl Report for CreatedReport {
    fn text(&self) -> String {
        format!("{} created: {}", self.task.id, self.task.title)
    }
}

/// `show`: the header, metadata, non-empty text fields, and links.
#[derive(Serialize)]
struct ShowReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    view: TaskView,
}

impl ShowReport {
    fn new(reply: Value) -> Result<Self, Error> {
        let view = decode(&reply)?;
        Ok(Self { reply, view })
    }
}

impl Report for ShowReport {
    fn text(&self) -> String {
        let task = &self.view.task;
        let mut lines = vec![task_header(task), metadata(task)];
        for (name, text) in [
            ("goal", &task.goal),
            ("plan", &task.plan),
            ("acceptance", &task.acceptance),
            ("review", &task.review),
            ("summary", &task.summary),
        ] {
            if !text.is_empty() {
                lines.push(format!("## {name}"));
                lines.push(text.clone());
            }
        }
        lines.extend(
            self.view
                .links
                .iter()
                .map(|link| format!("{} {}", link.kind, link.to)),
        );
        lines.join("\n")
    }
}

/// The first line shared by `show` and `brief`.
fn task_header(task: &Task) -> String {
    let stage = task
        .stage
        .map(|stage| stage.to_string())
        .unwrap_or_else(|| "-".into());
    format!(
        "{} [{}/{}] {} {} {:?}",
        task.id, task.status, stage, task.priority, task.kind, task.title
    )
}

/// The compact second line of `show` and `brief`.
fn metadata(task: &Task) -> String {
    let labels = if task.labels.is_empty() {
        "-".into()
    } else {
        task.labels.join(", ")
    };
    let assignee = task.assignee.as_deref().unwrap_or("-");
    let parent = task.parent.as_deref().unwrap_or("-");
    format!(
        "labels: {labels}  assignee: {assignee}  parent: {parent}  version: {}",
        task.version
    )
}

/// `show --field`: the server's projected JSON, with just its values in text.
#[derive(Serialize)]
struct FieldsReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    fields: Vec<String>,
}

impl Report for FieldsReport {
    fn text(&self) -> String {
        self.fields
            .iter()
            .map(|field| field_value(&self.reply["task"], field))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn field_value(task: &Value, field: &str) -> String {
    match task.get(field) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_string)
            })
            .collect::<Vec<_>>()
            .join(", "),
        Some(value) => value.to_string(),
    }
}

/// `list`: one line per task, or `no tasks`.
#[derive(Serialize)]
struct ListReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    tasks: Vec<Task>,
}

impl ListReport {
    fn new(reply: Value) -> Result<Self, Error> {
        let list: TaskList = decode(&reply)?;
        Ok(Self {
            reply,
            tasks: list.tasks,
        })
    }
}

impl Report for ListReport {
    fn text(&self) -> String {
        if self.tasks.is_empty() {
            return "no tasks".into();
        }
        self.tasks
            .iter()
            .map(|task| {
                format!(
                    "{}  {}  {}  {}  {}",
                    task.id, task.status, task.priority, task.kind, task.title
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// `set`: `<id> v<new>: set <fields>`.
#[derive(Serialize)]
struct SetReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    id: String,
    #[serde(skip)]
    version: u64,
    #[serde(skip)]
    fields: Vec<&'static str>,
}

impl SetReport {
    fn new(reply: Value, fields: Vec<&'static str>) -> Result<Self, Error> {
        let task = mutation_task(&reply)?;
        Ok(Self {
            reply,
            id: task.id,
            version: task.version,
            fields,
        })
    }
}

impl Report for SetReport {
    fn text(&self) -> String {
        format!(
            "{} v{}: set {}",
            self.id,
            self.version,
            self.fields.join(", ")
        )
    }
}

/// `move`: `<id> v<new>: [<old> -> ]<new>`.
#[derive(Serialize)]
struct MoveReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    id: String,
    #[serde(skip)]
    version: u64,
    #[serde(skip)]
    from: Option<Status>,
    #[serde(skip)]
    to: Destination,
}

impl MoveReport {
    fn new(reply: Value, to: Destination) -> Result<Self, Error> {
        let task = mutation_task(&reply)?;
        let from = previous_status(&reply);
        Ok(Self {
            reply,
            id: task.id,
            version: task.version,
            from,
            to,
        })
    }
}

impl Report for MoveReport {
    fn text(&self) -> String {
        let from = self
            .from
            .map(|status| format!("{status} -> "))
            .unwrap_or_default();
        format!("{} v{}: {from}{}", self.id, self.version, self.to)
    }
}

/// A move response may carry the old status beside the task or in its event.
fn previous_status(reply: &Value) -> Option<Status> {
    [
        reply.get("from"),
        reply.get("previous_status"),
        reply.get("old_status"),
        reply.get("previous"),
        reply.pointer("/event/data/from"),
    ]
    .into_iter()
    .flatten()
    .find_map(|value| value.as_str().and_then(|text| text.parse().ok()))
}

/// `comment`: `<id>: <kind> added`.
#[derive(Serialize)]
struct CommentReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    id: String,
    #[serde(skip)]
    kind: EventKind,
}

impl CommentReport {
    fn new(reply: Value, id: String, kind: EventKind) -> Self {
        Self { reply, id, kind }
    }
}

impl Report for CommentReport {
    fn text(&self) -> String {
        format!("{}: {} added", self.id, self.kind)
    }
}

/// `link`: `<id> [no longer ]<kind> <other>`.
#[derive(Serialize)]
struct LinkReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    id: String,
    #[serde(skip)]
    to: String,
    #[serde(skip)]
    kind: LinkKind,
    #[serde(skip)]
    remove: bool,
}

impl LinkReport {
    fn new(
        reply: Value,
        id: String,
        to: String,
        kind: LinkKind,
        remove: bool,
    ) -> Self {
        Self {
            reply,
            id,
            to,
            kind,
            remove,
        }
    }
}

impl Report for LinkReport {
    fn text(&self) -> String {
        let action = if self.remove { "no longer " } else { "" };
        format!("{} {action}{} {}", self.id, self.kind, self.to)
    }
}

/// `log`: one compact line per event. JSON and TOON keep the full history.
#[derive(Serialize)]
struct EventsReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    events: Vec<TaskEvent>,
}

impl EventsReport {
    fn new(reply: Value) -> Result<Self, Error> {
        let history: TaskEvents = decode(&reply)?;
        Ok(Self {
            reply,
            events: history.events,
        })
    }
}

impl Report for EventsReport {
    fn text(&self) -> String {
        self.events
            .iter()
            .map(event_line)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn event_line(event: &TaskEvent) -> String {
    let mut line =
        format!("{} {} {}", event_clock(event.at), event.actor, event.kind);
    if let Some(what) = event_data(&event.data) {
        line.push(' ');
        line.push_str(&what);
    }
    if !event.body.is_empty() {
        line.push_str("  ");
        line.push_str(&event_excerpt(&event.body));
    }
    line
}

/// What a `set` or `transition` changed, from the event's data: the
/// field names, a link (`blocks hmsz`, `unlinks blocks hmsz`), or the move
/// (`ready -> in-progress/implement`).
fn event_data(data: &serde_json::Value) -> Option<String> {
    let text = |key: &str| data.get(key).and_then(|v| v.as_str());
    if let Some(fields) = data.get("fields").and_then(|v| v.as_array()) {
        let names: Vec<&str> = fields.iter().filter_map(|v| v.as_str()).collect();
        return Some(names.join(", "));
    }
    if let (Some(link), Some(to)) = (text("link"), text("to")) {
        let removed = data.get("removed").and_then(|v| v.as_bool()) == Some(true);
        let verb = if removed { "unlinks " } else { "" };
        return Some(format!("{verb}{link} {to}"));
    }
    if let (Some(from), Some(to)) = (text("from"), text("to")) {
        return Some(format!("{from} -> {to}"));
    }
    None
}

/// The first line, shortened only when it would make the log unwieldy.
fn event_excerpt(body: &str) -> String {
    const MAX_CHARS: usize = 80;
    let first = body.lines().next().unwrap_or_default();
    let more = body.lines().nth(1).is_some();
    let mut excerpt: String = first.chars().take(MAX_CHARS).collect();
    if more || first.chars().count() > MAX_CHARS {
        excerpt.push('…');
    }
    excerpt
}

fn event_clock(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|at| at.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_else(|| "?".into())
}

/// `brief`: the task's working fields, links, and recent human comments.
/// Structured output keeps every fetched event; `--last` limits only text.
#[derive(Serialize)]
struct BriefReport {
    task: Task,
    links: Vec<specdev_api::task::Link>,
    events: Vec<TaskEvent>,
    #[serde(skip)]
    comments: Vec<TaskEvent>,
}

impl BriefReport {
    fn new(view: TaskView, history: TaskEvents, last: Option<usize>) -> Self {
        let mut comments: Vec<TaskEvent> = history
            .events
            .iter()
            .filter(|event| event.kind.is_comment())
            .cloned()
            .collect();
        if let Some(last) = last
            && comments.len() > last
        {
            comments.drain(..comments.len() - last);
        }
        Self {
            task: view.task,
            links: view.links,
            events: history.events,
            comments,
        }
    }
}

impl Report for BriefReport {
    fn text(&self) -> String {
        let task = &self.task;
        let mut lines = vec![task_header(task), metadata(task)];
        for (name, text) in [
            ("goal", &task.goal),
            ("plan", &task.plan),
            ("acceptance", &task.acceptance),
        ] {
            if !text.is_empty() {
                lines.push(format!("## {name}"));
                lines.push(text.clone());
            }
        }
        if !task.scope.is_empty() {
            lines.push(format!("scope: {}", task.scope.join(", ")));
        }
        lines.extend(
            self.links
                .iter()
                .map(|link| format!("{} {}", link.kind, link.to)),
        );
        if !self.comments.is_empty() {
            lines.push("## comments".into());
            for (index, event) in self.comments.iter().enumerate() {
                if index > 0 {
                    lines.push(String::new());
                }
                lines.push(format!(
                    "{} {} {}",
                    event_clock(event.at),
                    event.actor,
                    event.kind
                ));
                lines.push(event.body.clone());
            }
        }
        lines.join("\n")
    }
}

/// Mutation routes return a task, or a wrapper containing one.
fn mutation_task(reply: &Value) -> Result<Task, Error> {
    decode(reply.get("task").unwrap_or(reply))
}

/// Read the typed fields needed for text while keeping the server's JSON
/// untouched for `--format json|toon`.
fn decode<T: DeserializeOwned>(reply: &Value) -> Result<T, Error> {
    serde_json::from_value(reply.clone()).map_err(|err| {
        Error::Service(format!(
            "specdev-server sent an unreadable task response: {err}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task() -> Task {
        Task {
            id: "k7f3".into(),
            project: "p".into(),
            title: "Ship task commands".into(),
            kind: Kind::Feature,
            status: Status::InProgress,
            stage: Some(specdev_api::task::Stage::Implement),
            priority: Priority::P1,
            risk: Risk::Safe,
            labels: vec!["api".into(), "task-store".into()],
            assignee: Some("worker-2".into()),
            parent: Some("a2b3".into()),
            source: Some("specs/tracks/task-store.md".into()),
            scope: vec!["src/issue.rs".into()],
            goal: "Create and read stored tasks.".into(),
            plan: "Call the task routes.".into(),
            acceptance: "The CLI tests pass.".into(),
            review: "Pending.".into(),
            summary: "Done.".into(),
            created: 1,
            updated: 2,
            version: 3,
        }
    }

    #[test]
    fn created_and_list_keep_one_line_per_item() {
        let task = task();
        let created =
            CreatedReport::new(serde_json::to_value(&task).unwrap()).unwrap();
        assert_eq!(created.text(), "k7f3 created: Ship task commands");
        let list = TaskList {
            tasks: vec![task.clone()],
        };
        assert_eq!(
            ListReport::new(serde_json::to_value(&list).unwrap())
                .unwrap()
                .text(),
            "k7f3  in-progress  p1  feature  Ship task commands"
        );
        assert_eq!(
            ListReport::new(serde_json::json!({"tasks": []}))
                .unwrap()
                .text(),
            "no tasks"
        );
        assert_eq!(
            serde_json::from_str::<Value>(
                &output::render(&created, Format::Json).unwrap()
            )
            .unwrap(),
            serde_json::to_value(task).unwrap()
        );
    }

    #[test]
    fn show_prints_metadata_text_fields_and_links() {
        let view = TaskView {
            task: task(),
            links: vec![
                specdev_api::task::Link {
                    from: "k7f3".into(),
                    to: "a2b3".into(),
                    kind: specdev_api::task::LinkKind::Relates,
                },
                specdev_api::task::Link {
                    from: "k7f3".into(),
                    to: "c4d5".into(),
                    kind: specdev_api::task::LinkKind::Blocks,
                },
            ],
        };
        assert_eq!(
            ShowReport::new(serde_json::to_value(view).unwrap())
                .unwrap()
                .text(),
            "k7f3 [in-progress/implement] p1 feature \"Ship task commands\"\n\
             labels: api, task-store  assignee: worker-2  parent: a2b3  version: 3\n\
             ## goal\nCreate and read stored tasks.\n\
             ## plan\nCall the task routes.\n\
             ## acceptance\nThe CLI tests pass.\n\
             ## review\nPending.\n\
             ## summary\nDone.\n\
             relates a2b3\nblocks c4d5"
        );
    }

    #[test]
    fn show_omits_empty_text_and_marks_missing_metadata() {
        let mut task = task();
        task.stage = None;
        task.labels.clear();
        task.assignee = None;
        task.parent = None;
        task.goal.clear();
        task.plan.clear();
        task.acceptance.clear();
        task.review.clear();
        task.summary.clear();
        let view = TaskView {
            task,
            links: vec![],
        };
        assert_eq!(
            ShowReport::new(serde_json::to_value(view).unwrap())
                .unwrap()
                .text(),
            "k7f3 [in-progress/-] p1 feature \"Ship task commands\"\n\
             labels: -  assignee: -  parent: -  version: 3"
        );
    }

    #[test]
    fn field_values_are_compact_and_json_is_the_server_projection() {
        let reply = serde_json::json!({
            "task": {
                "title": "Ship task commands",
                "labels": ["api", "task-store"],
                "version": 3,
                "parent": null,
            },
            "links": [],
        });
        let report = FieldsReport {
            reply: reply.clone(),
            fields: vec![
                "title".into(),
                "labels".into(),
                "version".into(),
                "parent".into(),
            ],
        };
        assert_eq!(report.text(), "Ship task commands\napi, task-store\n3\n");
        assert_eq!(
            serde_json::from_str::<Value>(
                &output::render(&report, Format::Json).unwrap()
            )
            .unwrap(),
            reply
        );
    }

    #[test]
    fn list_query_contains_only_supplied_filters_and_encodes_values() {
        let query = ListQuery {
            status: Some(Status::InProgress),
            kind: Some(Kind::Feature),
            priority: Some(Priority::P1),
            label: Some("task store&x".into()),
            assignee: Some("worker-2".into()),
            updated_since: Some(42),
        };
        assert_eq!(
            list_path(&query),
            "/v1/tasks?status=in-progress&kind=feature&priority=p1&label=task%20store%26x&assignee=worker-2&updated_since=42"
        );
        assert_eq!(
            list_path(&ListQuery {
                status: None,
                kind: None,
                priority: None,
                label: None,
                assignee: None,
                updated_since: None,
            }),
            v1::TASKS
        );
    }

    #[test]
    fn explicit_agent_names_are_checked() {
        assert_eq!(agent_name(Some("worker-2")).unwrap(), "worker-2");
        let error = agent_name(Some("Worker")).unwrap_err().to_string();
        assert!(
            error.starts_with("agent names match [a-z0-9-]{1,32}"),
            "{error}"
        );
    }

    #[test]
    fn destinations_parse_an_optional_stage() {
        let to: Destination = "in-progress/implement".parse().unwrap();
        assert_eq!(
            to,
            Destination {
                status: Status::InProgress,
                stage: Some(specdev_api::task::Stage::Implement),
            }
        );
        assert_eq!(to.to_string(), "in-progress/implement");
        assert_eq!("ready".parse::<Destination>().unwrap().to_string(), "ready");
        assert!("in-progress/nope".parse::<Destination>().is_err());
    }

    #[test]
    fn mutation_reports_use_the_new_version_and_an_optional_old_status() {
        let mut changed = task();
        changed.version = 4;
        changed.plan = "Use the set route.".into();
        let report =
            SetReport::new(serde_json::to_value(&changed).unwrap(), vec!["plan"])
                .unwrap();
        assert_eq!(report.text(), "k7f3 v4: set plan");

        changed.version = 5;
        let to: Destination = "in-progress/implement".parse().unwrap();
        let with_old = serde_json::json!({"task": changed, "from": "ready"});
        assert_eq!(
            MoveReport::new(with_old, to).unwrap().text(),
            "k7f3 v5: ready -> in-progress/implement"
        );
        let without_old = serde_json::to_value(task()).unwrap();
        assert_eq!(
            MoveReport::new(without_old, to).unwrap().text(),
            "k7f3 v3: in-progress/implement"
        );
    }

    #[test]
    fn comment_bodies_are_nonempty_and_count_characters() {
        assert_eq!(
            comment_body(Some("  keep me \n".into())).unwrap(),
            "  keep me \n"
        );
        assert!(comment_body(Some(" \n".into())).is_err());
        let error = comment_body(Some("é".repeat(MAX_COMMENT + 1)))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("maximum is {MAX_COMMENT}")),
            "{error}"
        );
    }

    #[test]
    fn log_lines_name_what_a_set_or_move_changed() {
        use serde_json::json;
        assert_eq!(
            event_data(&json!({"fields": ["title", "priority"]})).as_deref(),
            Some("title, priority")
        );
        assert_eq!(
            event_data(&json!({"link": "blocks", "to": "hmsz", "removed": false}))
                .as_deref(),
            Some("blocks hmsz")
        );
        assert_eq!(
            event_data(&json!({"link": "blocks", "to": "hmsz", "removed": true}))
                .as_deref(),
            Some("unlinks blocks hmsz")
        );
        assert_eq!(
            event_data(&json!({"from": "ready", "to": "in-progress/implement"}))
                .as_deref(),
            Some("ready -> in-progress/implement")
        );
        assert_eq!(event_data(&serde_json::Value::Null), None);
    }

    #[test]
    fn text_values_may_start_with_a_dash() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(subcommand)]
            command: IssueCommands,
        }
        let cli = Cli::try_parse_from([
            "issue",
            "new",
            "t",
            "--kind",
            "chore",
            "--plan",
            "- [ ] one",
        ])
        .unwrap();
        let IssueCommands::New { plan, .. } = cli.command else {
            panic!("not new");
        };
        assert_eq!(plan.as_deref(), Some("- [ ] one"));
    }

    #[test]
    fn a_conflict_uses_the_current_version_from_the_server() {
        let error = Error::Service(
            "specdev-server: task k7f3 is at version 5; reload it and retry (conflict)".into(),
        );
        let error = conflict_error(error, "k7f3", 3);
        assert_eq!(
            conflict_line(&error),
            Some("k7f3: stale version 3, current is 5; re-read with issue show")
        );
        let other = Error::Service("specdev-server: offline (store)".into());
        assert!(conflict_line(&conflict_error(other, "k7f3", 3)).is_none());
    }

    #[test]
    fn event_excerpts_keep_the_first_line_and_mark_omissions() {
        assert_eq!(event_excerpt("done"), "done");
        assert_eq!(event_excerpt("first\nsecond"), "first…");
        assert_eq!(event_excerpt("first\n"), "first");
        let long = "é".repeat(81);
        assert_eq!(event_excerpt(&long), format!("{}…", "é".repeat(80)));
    }
}

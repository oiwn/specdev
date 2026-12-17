//! `specdev task`: tasks stored by `specdev-server`. `show` renders one
//! Markdown body; lists, events, and writes stay compact. JSON and TOON keep
//! the server's records, and `show --field` prints only the requested values.
//! `next` is computed here from the task list, so its structured output has
//! a shape of its own.

// Consumed by the TUI task browser; kept here beside the task client calls.
mod body;
#[allow(dead_code)]
pub(crate) mod cache;
mod diff;
mod files;
mod next;
mod pipeline;

use std::fmt;
use std::fs;
use std::io::{IsTerminal, Read};
use std::path::Path;
use std::str::FromStr;

use clap::{Args, Subcommand};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use specdev_api::routes;
use specdev_api::task::{
    CommentRequest, EventKind, Kind, LinkKind, LinkRequest, ListQuery, MAX_BODY,
    MAX_COMMENT, NewTask, Priority, Risk, SetIntent, SetRequest, Status, Task,
    TaskEvent, TaskEvents, TaskList, TaskPatch, TaskView, valid_task_slug,
};

use crate::Error;
use crate::config::Config;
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
pub enum TaskCommands {
    /// Create a task; prints `<id> created: <title>`
    New {
        /// What needs doing
        title: String,
        /// Readable task name (5–40 characters: lowercase letters, digits, single hyphens)
        #[arg(long, value_parser = parse_task_slug)]
        slug: String,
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
        /// The complete Markdown task body
        #[arg(long, allow_hyphen_values = true, conflicts_with = "body_file")]
        body: Option<String>,
        /// Read the Markdown task body from this path, or stdin with `-`
        #[arg(long, value_name = "PATH|-")]
        body_file: Option<String>,
    },
    /// Print a task, or just the values named by --field
    Show {
        /// The task id or slug
        id: String,
        /// Print only this task field; repeat for several
        #[arg(long, action = clap::ArgAction::Append, value_name = "NAME")]
        field: Vec<String>,
    },
    /// Apply exact-match replacements to the Markdown body
    Edit {
        /// The task id or slug
        id: String,
        /// Version the caller read
        #[arg(long)]
        version: u64,
        /// Text to replace; repeat once for each --new
        #[arg(long, action = clap::ArgAction::Append, allow_hyphen_values = true, value_name = "TEXT")]
        old: Vec<String>,
        /// Replacement text; repeat once for each --old
        #[arg(long, action = clap::ArgAction::Append, allow_hyphen_values = true, value_name = "TEXT")]
        new: Vec<String>,
    },
    /// Tick or untick a checkbox in a Markdown body section
    Tick {
        /// The task id or slug
        id: String,
        /// The `##` section heading text
        section: String,
        /// The 1-based checkbox index within the section
        n: usize,
        /// Untick the checkbox instead of ticking it
        #[arg(long)]
        undo: bool,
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
        /// The task id or slug
        id: String,
        /// Version the caller read
        #[arg(long)]
        version: Option<u64>,
        #[command(subcommand)]
        action: Option<SetAction>,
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
        /// Replacement Markdown task body
        #[arg(long, allow_hyphen_values = true)]
        body: Option<String>,
    },
    /// Advance one pipeline step, or walk to a later position with --to
    Advance {
        /// The task id or slug
        id: String,
        /// Target: draft, ready, approval, or an in-progress stage
        #[arg(long)]
        to: Option<String>,
        /// Why this start may go ahead although the task's files overlap an in-progress task's; the reason goes on both timelines
        #[arg(long, value_name = "REASON", allow_hyphen_values = true)]
        overlap: Option<String>,
    },
    /// Block an open task until the human decides where it goes next
    Block {
        /// The task id or slug
        id: String,
        /// Why the task cannot proceed
        #[arg(long)]
        reason: String,
    },
    /// Record that the human approved a draft
    Approve {
        /// The task id or slug
        id: String,
    },
    /// Change the implementation scope with a recorded reason
    Scope {
        /// The task id or slug
        id: String,
        #[command(subcommand)]
        action: ScopeAction,
    },
    /// Finish accepted tasks and write their CHANGELOG entries
    Done {
        /// Task ids or slugs; every task is checked before any is closed
        #[arg(required = true)]
        ids: Vec<String>,
        /// Show what would close without moving tasks or writing files
        #[arg(long)]
        dry_run: bool,
    },
    /// Drop tasks that will not be done; no CHANGELOG entry is written
    Drop {
        /// Task ids or slugs; every task is checked before any is dropped
        #[arg(required = true)]
        ids: Vec<String>,
        /// Why the tasks will not be done
        #[arg(long)]
        reason: String,
        /// Show what would be dropped without moving tasks
        #[arg(long)]
        dry_run: bool,
    },
    /// Append a comment-like event; body comes from --body or stdin
    Comment {
        /// The task id or slug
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
        /// The task id or slug
        id: String,
        /// Relationship kind
        #[arg(value_parser = parse_enum::<LinkKind>)]
        kind: LinkKind,
        /// The other task's id or slug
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
        /// The task id or slug
        id: String,
    },
    /// Print a worker's brief, optionally limited to the last N comments
    Brief {
        /// The task id or slug
        id: String,
        /// Only the last N comment-like events
        #[arg(long, value_name = "N")]
        last: Option<usize>,
    },
    /// List pairs of open tasks that plan to change the same file
    Conflicts {
        /// Only the pairs that include this task (id or slug)
        id: Option<String>,
    },
    /// Suggest which ready tasks can start together, and why the others wait
    Next,
}

#[derive(Subcommand, Debug, PartialEq)]
pub enum SetAction {
    /// Name a task, or rename one that already has a slug
    Slug {
        /// Readable task name (5–40 characters: lowercase letters, digits, single hyphens)
        #[arg(value_parser = parse_task_slug)]
        slug: String,
        /// Version the caller read
        #[arg(long)]
        version: Option<u64>,
    },
}

#[derive(Subcommand, Debug, PartialEq)]
pub enum ScopeAction {
    /// Add project-relative paths
    Add {
        /// Paths to add
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<String>,
        /// Why the implementation scope needs them
        #[arg(long)]
        reason: String,
    },
    /// Remove project-relative paths
    Rm {
        /// Paths to remove
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<String>,
        /// Why the implementation scope no longer needs them
        #[arg(long)]
        reason: String,
    },
}

/// Parse an API enum with its wire vocabulary and list of accepted values.
fn parse_enum<T>(value: &str) -> Result<T, String>
where
    T: FromStr,
    T::Err: fmt::Display,
{
    value.parse().map_err(|err: T::Err| err.to_string())
}

fn parse_task_slug(value: &str) -> Result<String, String> {
    if valid_task_slug(value) {
        Ok(value.to_string())
    } else {
        Err(format!(
            "invalid task slug '{value}'; expected 5–40 characters: lowercase letters, digits, single hyphens, e.g. sync-pi-store"
        ))
    }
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
    command: TaskCommands,
    explicit_name: Option<&str>,
    format: Format,
) -> Result<(), Error> {
    let client = Client::from_env()?.with_agent(agent_name(explicit_name)?);
    match command {
        TaskCommands::New {
            title,
            slug,
            kind,
            priority,
            risk,
            labels,
            parent,
            source,
            scope,
            body,
            body_file,
        } => {
            let config = task_config()?;
            let body = new_body(body, body_file, &config)?;
            validate_body(&body, &config)?;
            let request = NewTask {
                slug,
                title,
                kind,
                priority,
                risk,
                labels,
                parent,
                source,
                scope,
                body,
                // Legacy wire fields stay empty until their removal.
                goal: String::new(),
                plan: String::new(),
                acceptance: String::new(),
            };
            let reply: Value = client.post(routes::TASKS, &request)?;
            let created = CreatedReport::new(reply)?;
            // The new task's scope names the files it plans to change; the
            // store learns them now so `conflicts` and `next` can see them.
            if !created.task.scope.is_empty()
                && let Some(warning) = files::sync_at(&client, &created.task)
            {
                warn(&warning);
            }
            output::emit(&created, format)
        }
        TaskCommands::Show { id, field } => {
            let path = routes::TASK.replace("{id}", &id);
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
        TaskCommands::Edit {
            id,
            version,
            old,
            new,
        } => {
            let pairs = edit_pairs(old, new)?;
            let config = task_config()?;
            let reply = update_body(
                &client,
                &id,
                Some(version),
                &config,
                None,
                |task, _| {
                    body::apply_edits(&task.body, &pairs)
                        .map_err(|error| Error::Usage(error.to_string()))
                },
            )?;
            output::emit(&SetReport::new(reply, id, vec!["body"])?, format)
        }
        TaskCommands::Tick {
            id,
            section,
            n,
            undo,
        } => {
            let config = task_config()?;
            let reply =
                update_body(&client, &id, None, &config, None, |task, intent| {
                    tick_body(&task.body, &section, n, !undo, intent)
                })?;
            output::emit(&SetReport::new(reply, id, vec!["body"])?, format)
        }
        TaskCommands::List {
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
        TaskCommands::Set {
            id,
            version,
            action,
            title,
            kind,
            priority,
            risk,
            labels,
            assignee,
            parent,
            source,
            body,
        } => {
            let (slug, action_version) = match action {
                None => (None, None),
                Some(SetAction::Slug { slug, version }) => (Some(slug), version),
            };
            let version = match (version, action_version) {
                (Some(version), Some(action_version))
                    if version != action_version =>
                {
                    return Err(Error::Usage(
                        "task set received two different --version values".into(),
                    ));
                }
                (version, action_version) => {
                    version.or(action_version).ok_or_else(|| {
                        Error::Usage("task set needs --version <N>".into())
                    })?
                }
            };
            if let Some(body) = &body {
                validate_body(body, &task_config()?)?;
            }
            let patch = TaskPatch {
                slug,
                title,
                kind,
                priority,
                risk,
                grade: None,
                labels: (!labels.is_empty()).then_some(labels),
                assignee,
                parent,
                source,
                scope: None,
                body,
                // Legacy wire fields stay absent until their removal.
                goal: None,
                plan: None,
                acceptance: None,
                review: None,
                summary: None,
            };
            let fields = patch_fields(&patch);
            if fields.is_empty() {
                return Err(Error::Usage(
                    "task set needs at least one field: slug <slug>, --title, --kind, --priority, --risk, --label, --assignee, --parent, --source, or --body".into(),
                ));
            }
            let intent = if let Some(body) = &patch.body {
                let task = fetch_task(&client, &id)?;
                if version != task.version {
                    return Err(stale_version_error(&id, version, task.version));
                }
                body_intent(&task.body, body, None)
            } else {
                None
            };
            let request = SetRequest {
                version,
                patch,
                intent,
            };
            let reply: Value = client
                .post(&routes::TASK_SET.replace("{id}", &id), &request)
                .map_err(|err| conflict_error(err, &id, version))?;
            output::emit(&SetReport::new(reply, id, fields)?, format)
        }
        TaskCommands::Advance { id, to, overlap } => pipeline::advance(
            &client,
            &id,
            to.as_deref(),
            overlap.as_deref(),
            format,
        ),
        TaskCommands::Block { id, reason } => {
            pipeline::block(&client, &id, &reason, format)
        }
        TaskCommands::Approve { id } => pipeline::approve(&client, &id, format),
        TaskCommands::Scope { id, action } => {
            pipeline::scope(&client, &id, action, format)
        }
        TaskCommands::Done { ids, dry_run } => {
            pipeline::done(&client, &ids, dry_run, format)
        }
        TaskCommands::Drop {
            ids,
            reason,
            dry_run,
        } => pipeline::drop(&client, &ids, &reason, dry_run, format),
        TaskCommands::Comment { id, kind, body } => {
            let body = comment_body(body)?;
            let request = CommentRequest { kind, body };
            let reply: Value = client
                .post(&routes::TASK_COMMENT.replace("{id}", &id), &request)?;
            output::emit(&CommentReport::new(reply, id, kind), format)
        }
        TaskCommands::Link {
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
                .post(&routes::TASK_LINK.replace("{id}", &id), &request)
                .map_err(|err| conflict_error(err, &id, version))?;
            output::emit(&LinkReport::new(reply, id, to, kind, remove), format)
        }
        TaskCommands::Log { id } => {
            let reply: Value =
                client.get(&routes::TASK_EVENTS.replace("{id}", &id))?;
            output::emit(&EventsReport::new(reply)?, format)
        }
        TaskCommands::Brief { id, last } => {
            let view: TaskView = client.get(&routes::TASK.replace("{id}", &id))?;
            let history: TaskEvents =
                client.get(&routes::TASK_EVENTS.replace("{id}", &id))?;
            output::emit(&BriefReport::new(view, history, last), format)
        }
        TaskCommands::Conflicts { id } => {
            files::conflicts(&client, id.as_deref(), format)
        }
        TaskCommands::Next => next::next(&client, format),
    }
}

/// A problem that doesn't stop the command. It goes to stderr, so stdout
/// stays parseable in every format.
fn warn(message: &str) {
    eprintln!("warning: {message}");
}

fn task_config() -> Result<Config, Error> {
    Config::load(&crate::trust::project_root()?)
}

fn new_body(
    explicit: Option<String>,
    file: Option<String>,
    config: &Config,
) -> Result<String, Error> {
    if let Some(body) = explicit {
        return Ok(body);
    }
    if let Some(path) = file {
        if path == "-" {
            let mut body = String::new();
            std::io::stdin().read_to_string(&mut body)?;
            crate::calllog::record_stdin(&body);
            return Ok(body);
        }
        return Ok(fs::read_to_string(Path::new(&path))?);
    }
    Ok(body::template(
        &config.task.required_sections,
        &config.acceptance.default,
    ))
}

fn validate_body(body: &str, config: &Config) -> Result<(), Error> {
    let problems = crate::gate::validate(
        body,
        &config.task.required_sections,
        &config.task.optional_sections,
        MAX_BODY,
    );
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Error::Usage(format!(
            "invalid task body: {}",
            problems
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )))
    }
}

fn edit_pairs(
    old: Vec<String>,
    new: Vec<String>,
) -> Result<Vec<body::EditPair>, Error> {
    if old.is_empty() || old.len() != new.len() {
        return Err(Error::Usage(
            "task edit needs matching --old and --new pairs".into(),
        ));
    }
    Ok(old
        .into_iter()
        .zip(new)
        .map(|(old, new)| body::EditPair { old, new })
        .collect())
}

fn fetch_task(client: &Client, id: &str) -> Result<Task, Error> {
    let view: TaskView = client.get(&routes::TASK.replace("{id}", id))?;
    Ok(view.task)
}

/// One full list request for read-only commands that need several task fields.
/// Callers decide which statuses matter; keeping the fetch shared lets `check`
/// apply all of its store rules to the same snapshot.
pub(crate) fn load_tasks() -> Result<Vec<Task>, Error> {
    let client = Client::from_env()?;
    let reply: Value = client.get(routes::TASKS)?;
    Ok(decode::<TaskList>(&reply)?.tasks)
}

/// Open tasks are the pipeline positions from draft through approval, plus a
/// blocked task waiting for the human to decide where it goes next.
pub(crate) fn is_open(task: &Task) -> bool {
    matches!(
        task.status,
        Status::Draft
            | Status::Ready
            | Status::InProgress
            | Status::Approval
            | Status::Blocked
    )
}

fn body_patch(body: String) -> TaskPatch {
    TaskPatch {
        slug: None,
        title: None,
        kind: None,
        priority: None,
        risk: None,
        grade: None,
        labels: None,
        assignee: None,
        parent: None,
        source: None,
        scope: None,
        body: Some(body),
        // Legacy wire fields stay absent until their removal.
        goal: None,
        plan: None,
        acceptance: None,
        review: None,
        summary: None,
    }
}

fn body_intent(
    old: &str,
    new: &str,
    intent: Option<SetIntent>,
) -> Option<SetIntent> {
    intent.or_else(|| {
        (old != new).then(|| SetIntent::Edit {
            sections: diff::body_sections_diff(old, new),
        })
    })
}

fn tick_body(
    old: &str,
    section: &str,
    index: usize,
    checked: bool,
    intent: &mut Option<SetIntent>,
) -> Result<String, Error> {
    let new = body::tick(old, section, index, checked)
        .map_err(|error| Error::Usage(error.to_string()))?;
    let outline = crate::md::outline(old);
    let text = outline
        .section(section)
        .and_then(|range| {
            outline
                .checkboxes
                .iter()
                .filter(|checkbox| range.contains(&checkbox.line))
                .nth(index - 1)
        })
        .and_then(|checkbox| old.lines().nth(checkbox.line - 1))
        .and_then(|line| line.split_once(']'))
        .map_or("", |(_, text)| {
            text.strip_prefix([' ', '\t']).unwrap_or(text)
        });
    *intent = Some(SetIntent::Tick {
        section: section.into(),
        index,
        text: text.into(),
        checked,
    });
    Ok(new)
}

/// Read, transform, validate, and write a body. One conflict triggers one fresh
/// read and one retry; a second conflict is reported rather than looped.
fn update_body<F>(
    client: &Client,
    id: &str,
    expected_version: Option<u64>,
    config: &Config,
    intent: Option<SetIntent>,
    mut change: F,
) -> Result<Value, Error>
where
    F: FnMut(&Task, &mut Option<SetIntent>) -> Result<String, Error>,
{
    let mut task = fetch_task(client, id)?;
    if let Some(expected) = expected_version
        && expected != task.version
    {
        return Err(stale_version_error(id, expected, task.version));
    }
    let mut operation = intent.clone();
    let body = change(&task, &mut operation)?;
    validate_body(&body, config)?;
    let path = routes::TASK_SET.replace("{id}", id);
    let request = SetRequest {
        version: task.version,
        intent: body_intent(&task.body, &body, operation),
        patch: body_patch(body),
    };
    let first: Result<Value, Error> = client.post(&path, &request);
    let mut operation = intent;
    let body = match first {
        Ok(reply) => return Ok(reply),
        Err(error) if is_conflict(&error) => {
            task = fetch_task(client, id)?;
            change(&task, &mut operation).map_err(|error| {
                Error::Usage(format!(
                    "{error}; task {id} is now at version {}; re-read with task show",
                    task.version
                ))
            })?
        }
        Err(error) => return Err(conflict_error(error, id, task.version)),
    };
    validate_body(&body, config)?;
    let request = SetRequest {
        version: task.version,
        intent: body_intent(&task.body, &body, operation),
        patch: body_patch(body),
    };
    client
        .post(&path, &request)
        .map_err(|error| conflict_error(error, id, task.version))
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
    if !routes::valid_agent(&name) {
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
        routes::TASKS.into()
    } else {
        format!("{}?{}", routes::TASKS, params.join("&"))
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
        ("slug", patch.slug.is_some()),
        ("title", patch.title.is_some()),
        ("kind", patch.kind.is_some()),
        ("priority", patch.priority.is_some()),
        ("risk", patch.risk.is_some()),
        ("labels", patch.labels.is_some()),
        ("assignee", patch.assignee.is_some()),
        ("parent", patch.parent.is_some()),
        ("source", patch.source.is_some()),
        ("body", patch.body.is_some()),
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
    stale_version_error(id, version, current)
}

fn is_conflict(error: &Error) -> bool {
    matches!(error, Error::Service(message) if message.ends_with(" (conflict)"))
}

fn stale_version_error(id: &str, version: u64, current: u64) -> Error {
    Error::Service(format!(
        "{CONFLICT_PREFIX}{id}: stale version {version}, current is {current}; re-read with task show"
    ))
}

const CONFLICT_PREFIX: &str = "task-conflict: ";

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

/// `show`: a Markdown header block followed by the stored body verbatim.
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
        task_markdown(&self.view.task)
    }
}

/// The Markdown header block shared by `show` and `brief`.
fn task_header(task: &Task) -> String {
    let status = task.stage.map_or_else(
        || task.status.to_string(),
        |stage| format!("{}/{stage}", task.status),
    );
    let identity = task
        .slug
        .as_deref()
        .map_or_else(|| task.id.clone(), |slug| format!("{} · {slug}", task.id));
    let mut lines = vec![
        format!("# {}", task.title),
        format!(
            "{identity} · {status}{} · {} · {} · version {}",
            approval_mark(task),
            task.kind,
            task.priority,
            task.version
        ),
    ];
    if !task.labels.is_empty() {
        lines.push(format!("labels: {}", task.labels.join(", ")));
    }
    if let Some(owner) = &task.assignee {
        lines.push(format!("owner: {owner}"));
    }
    if !task.scope.is_empty() {
        lines.push(format!("scope: {}", task.scope.join(", ")));
    }
    lines.join("\n")
}

/// What the text reports add to the status of a draft the operator approved:
/// `draft · approved`, the mark they look for after approving. Approval is
/// the gate from draft to ready, so only a draft wears it: every task past
/// draft was approved to get there, and the word would sit on every line.
fn approval_mark(task: &Task) -> &'static str {
    if task.approved && task.status == Status::Draft {
        " · approved"
    } else {
        ""
    }
}

fn task_markdown(task: &Task) -> String {
    let mut markdown = task_header(task);
    if !task.body.is_empty() {
        markdown.push_str("\n\n");
        markdown.push_str(&task.body);
    }
    markdown
}

fn append_block(markdown: &mut String, block: &str) {
    if !markdown.ends_with("\n\n") {
        if markdown.ends_with('\n') {
            markdown.push('\n');
        } else {
            markdown.push_str("\n\n");
        }
    }
    markdown.push_str(block);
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

/// `list`: one line per task, or `no tasks`. The owner column is the
/// assignee: the agent that started the task, or `-` while there is none.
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
                    "{}  {}  {}  {}{}  {}  {}  {}",
                    task.id,
                    task.slug.as_deref().unwrap_or("-"),
                    task.assignee.as_deref().unwrap_or("-"),
                    task.status,
                    approval_mark(task),
                    task.priority,
                    task.kind,
                    task.title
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
    fn new(
        reply: Value,
        id: String,
        fields: Vec<&'static str>,
    ) -> Result<Self, Error> {
        let task = mutation_task(&reply)?;
        Ok(Self {
            reply,
            id,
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
    let (words, _) = event_words(event.kind, &event.data);
    let mut line = format!("{} {} {words}", event_clock(event.at), event.actor);
    if !event.body.is_empty() {
        line.push_str("  ");
        line.push_str(&event_excerpt(&event.body));
    }
    line
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EventWording {
    Tick(bool),
    Remark,
}

impl EventWording {
    pub(crate) fn tick_verb(checked: bool) -> &'static str {
        if checked { "ticked" } else { "unticked" }
    }
}

/// The rendered action and, for foldable actions, its class and section.
pub(crate) fn event_words(
    kind: EventKind,
    data: &Value,
) -> (String, Option<(EventWording, &str)>) {
    if kind == EventKind::Set {
        return set_words(data);
    }
    let words = match event_data(data) {
        Some(detail) => format!("{kind} {detail}"),
        None => kind.to_string(),
    };
    (words, None)
}

fn set_words(data: &Value) -> (String, Option<(EventWording, &str)>) {
    if let Some(intent) = data.get("intent")
        && let Some(words) = intent_words(intent)
    {
        return words;
    }

    let fields = data["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|field| !field.trim().is_empty())
        .collect::<Vec<_>>();
    let words = if fields.is_empty() {
        "set task fields".into()
    } else if let Some(changes) = data["changes"]
        .as_object()
        .filter(|changes| !changes.is_empty())
    {
        fields
            .into_iter()
            .map(|field| match field_change(changes.get(field)) {
                Some(change) => format!("set {field} {change}"),
                None => format!("set {field}"),
            })
            .collect::<Vec<_>>()
            .join("; ")
    } else {
        format!("set {}", fields.join(", "))
    };
    (words, None)
}

fn intent_words(intent: &Value) -> Option<(String, Option<(EventWording, &str)>)> {
    match intent["kind"].as_str()? {
        "tick" => {
            let section = intent["section"].as_str()?;
            let index = intent["index"].as_u64()?;
            let text = event_excerpt(intent["text"].as_str()?);
            let checked = intent["checked"].as_bool()?;
            let verb = EventWording::tick_verb(checked);
            let wording = EventWording::Tick(checked);
            Some((
                format!("{verb} {section} {index} \"{text}\""),
                Some((wording, section)),
            ))
        }
        "remark" => {
            let section = intent["section"].as_str()?;
            let verb = match intent["action"].as_str()? {
                "add" => "remark",
                "reword" => "reworded remark",
                "delete" => "deleted remark",
                _ => return None,
            };
            let mut words = format!("{verb} on {section}");
            if let Some(index) = intent["index"].as_u64() {
                words.push_str(&format!(" {index}"));
            }
            Some((words, Some((EventWording::Remark, section))))
        }
        "edit" => {
            let mut names = Vec::new();
            let (mut added, mut removed) = (0u64, 0u64);
            for section in intent["sections"].as_array()? {
                let name = section["name"].as_str()?;
                names.push(if name.is_empty() { "preamble" } else { name });
                added = added.saturating_add(section["added"].as_u64()?);
                removed = removed.saturating_add(section["removed"].as_u64()?);
            }
            (!names.is_empty()).then(|| {
                (
                    format!(
                        "edited {} (+{added} −{removed} lines)",
                        names.join(", ")
                    ),
                    None,
                )
            })
        }
        _ => None,
    }
}

fn field_change(change: Option<&Value>) -> Option<String> {
    let change = change?;
    let (from, to) = (change.get("from")?, change.get("to")?);
    let display = |value: &Value| {
        value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned)
    };
    if let (Some(from), Some(to)) = (from.as_array(), to.as_array()) {
        let diff = to
            .iter()
            .filter(|value| !from.contains(value))
            .map(|value| format!("+{}", display(value)))
            .chain(
                from.iter()
                    .filter(|value| !to.contains(value))
                    .map(|value| format!("-{}", display(value))),
            )
            .collect::<Vec<_>>();
        return (!diff.is_empty()).then(|| diff.join(" "));
    }
    Some(format!("{} → {}", display(from), display(to)))
}

/// Details for links, scope changes, transitions and other non-set events.
fn event_data(data: &Value) -> Option<String> {
    let text = |key: &str| data.get(key).and_then(|v| v.as_str());
    let strings = |key: &str| -> Vec<&str> {
        data.get(key)
            .and_then(|v| v.as_array())
            .map(|items| items.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default()
    };
    if data.get("fields").is_some() {
        return Some(strings("fields").join(", "));
    }
    if let (Some(link), Some(to)) = (text("link"), text("to")) {
        let removed = data.get("removed").and_then(|v| v.as_bool()) == Some(true);
        let verb = if removed { "unlinks " } else { "" };
        return Some(format!("{verb}{link} {to}"));
    }
    if data.get("add").is_some() || data.get("remove").is_some() {
        let paths: Vec<String> = strings("add")
            .into_iter()
            .map(|path| format!("+{path}"))
            .chain(strings("remove").into_iter().map(|path| format!("-{path}")))
            .collect();
        return (!paths.is_empty()).then(|| paths.join(" "));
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

/// When an event happened, in local time, relative to now.
pub(crate) fn event_clock(at: i64) -> String {
    event_when(at, chrono::Local::now())
}

/// `14:05` today, `yesterday 14:05`, `Mon 14:05` within the last week,
/// `Nov 28 14:05` earlier this year, `2025-11-28 14:05` before that.
pub(crate) fn event_when(at: i64, now: chrono::DateTime<chrono::Local>) -> String {
    use chrono::Datelike;
    let Some(at) = chrono::DateTime::from_timestamp_millis(at) else {
        return "?".into();
    };
    let at = at.with_timezone(&chrono::Local);
    let days = (now.date_naive() - at.date_naive()).num_days();
    let pattern = match days {
        0 => "%H:%M",
        1 => "yesterday %H:%M",
        2..=6 => "%a %H:%M",
        _ if at.year() == now.year() => "%b %-d %H:%M",
        _ => "%Y-%m-%d %H:%M",
    };
    at.format(pattern).to_string()
}

/// The local UTC offset the event times are shown in, such as `UTC+02:00`.
pub(crate) fn local_zone() -> String {
    chrono::Local::now().format("UTC%:z").to_string()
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
        let mut text = task_markdown(&self.task);
        if !self.links.is_empty() {
            append_block(
                &mut text,
                &self
                    .links
                    .iter()
                    .map(|link| format!("{} {}", link.kind, link.to))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        if !self.comments.is_empty() {
            append_block(&mut text, "## comments");
            for (index, event) in self.comments.iter().enumerate() {
                let comment = format!(
                    "{} {} {}\n{}",
                    event_clock(event.at),
                    event.actor,
                    event.kind,
                    event.body
                );
                if index == 0 {
                    text.push('\n');
                    text.push_str(&comment);
                } else {
                    append_block(&mut text, &comment);
                }
            }
        }
        text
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
            slug: None,
            title: "Ship task commands".into(),
            kind: Kind::Feature,
            status: Status::InProgress,
            stage: Some(specdev_api::task::Stage::Implement),
            priority: Priority::P1,
            risk: Risk::Safe,
            grade: None,
            labels: vec!["api".into(), "task-store".into()],
            assignee: Some("worker-2".into()),
            parent: Some("a2b3".into()),
            source: Some("specs/tracks/task-store.md".into()),
            scope: vec!["src/task.rs".into()],
            body: "## Plan\n\n- [ ] Call the task routes.\n\n## Acceptance\n\n- [ ] The CLI tests pass.\n".into(),
            goal: "Create and read stored tasks.".into(),
            plan: "Call the task routes.".into(),
            acceptance: "The CLI tests pass.".into(),
            review: "Pending.".into(),
            summary: "Done.".into(),
            attempts: 0,
            blocked_reason: None,
            approved: false,
            approved_scope: Vec::new(),
            baseline: Vec::new(),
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
            "k7f3  -  worker-2  in-progress  p1  feature  Ship task commands"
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
    fn show_prints_a_markdown_header_and_the_body_verbatim() {
        let view = TaskView {
            task: task(),
            links: vec![specdev_api::task::Link {
                from: "k7f3".into(),
                to: "a2b3".into(),
                kind: specdev_api::task::LinkKind::Relates,
            }],
        };
        assert_eq!(
            ShowReport::new(serde_json::to_value(&view).unwrap())
                .unwrap()
                .text(),
            "# Ship task commands\n\
             k7f3 · in-progress/implement · feature · p1 · version 3\n\
             labels: api, task-store\n\
             owner: worker-2\n\
             scope: src/task.rs\n\n\
             ## Plan\n\n- [ ] Call the task routes.\n\n## Acceptance\n\n- [ ] The CLI tests pass.\n"
        );
        let expected = serde_json::to_value(&view).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(
                &output::render(
                    &ShowReport::new(serde_json::to_value(view).unwrap()).unwrap(),
                    Format::Json,
                )
                .unwrap()
            )
            .unwrap(),
            expected
        );
    }

    #[test]
    fn show_omits_unset_metadata_and_an_empty_body() {
        let mut task = task();
        task.stage = None;
        task.labels.clear();
        task.assignee = None;
        task.scope.clear();
        task.body.clear();
        let view = TaskView {
            task,
            links: vec![],
        };
        assert_eq!(
            ShowReport::new(serde_json::to_value(view).unwrap())
                .unwrap()
                .text(),
            "# Ship task commands\nk7f3 · in-progress · feature · p1 · version 3"
        );
    }

    #[test]
    fn an_approved_draft_is_marked_in_show_and_list() {
        let mut approved = task();
        approved.id = "a1b2".into();
        approved.slug = Some("add-search-filters".into());
        approved.title = "Add search filters".into();
        approved.status = Status::Draft;
        approved.stage = None;
        approved.version = 1;
        approved.approved = true;
        approved.assignee = None;
        let view = TaskView {
            task: approved.clone(),
            links: vec![],
        };
        let report = ShowReport::new(serde_json::to_value(&view).unwrap()).unwrap();
        assert!(
            report.text().starts_with(
                "# Add search filters\n\
                 a1b2 · add-search-filters · draft · approved · feature · p1 · version 1\n"
            ),
            "{}",
            report.text()
        );
        // The structured formats stay the server's projection: the flag, not the word.
        let json = serde_json::from_str::<Value>(
            &output::render(&report, Format::Json).unwrap(),
        )
        .unwrap();
        assert_eq!(json["task"]["approved"], true);
        assert_eq!(json["task"]["status"], "draft");

        // A draft not approved yet, and a task past draft, carry no mark.
        let mut fresh = approved.clone();
        fresh.id = "c3d4".into();
        fresh.slug = None;
        fresh.approved = false;
        let mut started = task();
        started.approved = true;
        // Only the started task has an owner: the agent that started it.
        let list = TaskList {
            tasks: vec![approved, fresh, started],
        };
        let report = ListReport::new(serde_json::to_value(&list).unwrap()).unwrap();
        assert_eq!(
            report.text(),
            "a1b2  add-search-filters  -  draft · approved  p1  feature  Add search filters\n\
             c3d4  -  -  draft  p1  feature  Add search filters\n\
             k7f3  -  worker-2  in-progress  p1  feature  Ship task commands"
        );
        assert_eq!(
            serde_json::from_str::<Value>(
                &output::render(&report, Format::Json).unwrap()
            )
            .unwrap(),
            serde_json::to_value(&list).unwrap()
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
            "/tasks?status=in-progress&kind=feature&priority=p1&label=task%20store%26x&assignee=worker-2&updated_since=42"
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
            routes::TASKS
        );
    }

    #[test]
    fn open_statuses_cover_draft_through_approval_and_blocked() {
        for status in [
            Status::Draft,
            Status::Ready,
            Status::InProgress,
            Status::Approval,
            Status::Blocked,
        ] {
            let mut stored = task();
            stored.status = status;
            assert!(is_open(&stored), "{status} should be open");
        }
        for status in [Status::Done, Status::Dropped] {
            let mut stored = task();
            stored.status = status;
            assert!(!is_open(&stored), "{status} should be closed");
        }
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
    fn mutation_reports_use_the_new_version() {
        let mut changed = task();
        changed.version = 4;
        changed.body = "Use the set route.".into();
        let report = SetReport::new(
            serde_json::to_value(&changed).unwrap(),
            "k7f3".into(),
            vec!["body"],
        )
        .unwrap();
        assert_eq!(report.text(), "k7f3 v4: set body");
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
        assert_eq!(
            event_data(&json!({"add": ["src/a.rs"], "remove": ["src/b.rs"]}))
                .as_deref(),
            Some("+src/a.rs -src/b.rs")
        );
        assert_eq!(event_data(&serde_json::Value::Null), None);
    }

    #[test]
    fn set_event_words_describe_body_intents() {
        use serde_json::json;
        use specdev_api::task::EventKind::Set;

        let words = |intent| {
            event_words(Set, &json!({"fields": ["body"], "intent": intent})).0
        };
        assert_eq!(
            words(json!({"kind": "tick", "section": "Acceptance", "index": 2,
                "text": "cargo test passes", "checked": true})),
            "ticked Acceptance 2 \"cargo test passes\""
        );
        assert_eq!(
            words(json!({"kind": "tick", "section": "Acceptance", "index": 2,
                "text": "é".repeat(81), "checked": false})),
            format!("unticked Acceptance 2 \"{}…\"", "é".repeat(80))
        );
        for (action, expected) in [
            ("add", "remark on Plan 3"),
            ("reword", "reworded remark on Plan 3"),
            ("delete", "deleted remark on Plan 3"),
        ] {
            assert_eq!(
                words(
                    json!({"kind": "remark", "action": action, "section": "Plan", "index": 3})
                ),
                expected
            );
        }
        assert_eq!(
            words(json!({"kind": "remark", "action": "add", "section": "Plan"})),
            "remark on Plan"
        );
        assert_eq!(
            words(json!({"kind": "edit", "sections": [
                {"name": "Plan", "added": 6, "removed": 2},
                {"name": "Review", "added": 1, "removed": 0}
            ]})),
            "edited Plan, Review (+7 −2 lines)"
        );
    }

    #[test]
    fn set_event_words_describe_field_changes_and_legacy_events() {
        use serde_json::json;
        use specdev_api::task::EventKind::Set;

        let words = |data| event_words(Set, &data).0;
        assert_eq!(
            words(json!({"fields": ["priority", "labels"], "changes": {
                "priority": {"from": "p2", "to": "p1"},
                "labels": {"from": ["api"], "to": ["api", "tui"]}
            }})),
            "set priority p2 → p1; set labels +tui"
        );
        assert_eq!(
            words(json!({"fields": ["labels"], "changes": {
                "labels": {"from": ["api", "old"], "to": ["api", "tui"]}
            }})),
            "set labels +tui -old"
        );
        assert_eq!(words(json!({"fields": ["body"]})), "set body");
        assert_eq!(
            words(json!({"fields": ["priority", "labels"]})),
            "set priority, labels"
        );
        assert_eq!(
            words(json!({"fields": ["body"], "intent": {"kind": "future"}})),
            "set body"
        );
        for data in [Value::Null, json!({}), json!({"fields": [null, " "]})] {
            assert_eq!(words(data), "set task fields");
        }
    }

    #[test]
    fn event_times_carry_the_day_when_it_is_not_today() {
        use chrono::TimeZone;
        let local = |y, m, d, h, min| {
            chrono::Local
                .with_ymd_and_hms(y, m, d, h, min, 0)
                .earliest()
                .unwrap()
        };
        let now = local(2026, 12, 5, 12, 0);
        let when =
            |y, m, d| event_when(local(y, m, d, 9, 7).timestamp_millis(), now);
        assert_eq!(when(2026, 12, 5), "09:07");
        assert_eq!(when(2026, 12, 4), "yesterday 09:07");
        assert_eq!(when(2026, 12, 1), "Tue 09:07");
        assert_eq!(when(2026, 11, 28), "Nov 28 09:07");
        assert_eq!(when(2025, 11, 28), "2025-11-28 09:07");
    }

    #[test]
    fn text_values_may_start_with_a_dash() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(subcommand)]
            command: TaskCommands,
        }
        let cli = Cli::try_parse_from([
            "task",
            "new",
            "t",
            "--slug",
            "text-values",
            "--kind",
            "chore",
            "--body",
            "- [ ] one",
        ])
        .unwrap();
        let TaskCommands::New { slug, body, .. } = cli.command else {
            panic!("not new");
        };
        assert_eq!(slug, "text-values");
        assert_eq!(body.as_deref(), Some("- [ ] one"));

        let cli = Cli::try_parse_from([
            "task",
            "edit",
            "k7f3",
            "--version",
            "3",
            "--old",
            "- [ ] one",
            "--new",
            "- [x] one",
        ])
        .unwrap();
        let TaskCommands::Edit { old, new, .. } = cli.command else {
            panic!("not edit");
        };
        let pairs = edit_pairs(old, new).unwrap();
        assert_eq!(pairs[0].old, "- [ ] one");
    }

    #[test]
    fn set_slug_parses_with_a_version_after_the_subcommand() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(subcommand)]
            command: TaskCommands,
        }
        let cli = Cli::try_parse_from([
            "task",
            "set",
            "sync-pi-store",
            "slug",
            "sync-store-api",
            "--version",
            "3",
        ])
        .unwrap();
        let TaskCommands::Set {
            id,
            version,
            action,
            ..
        } = cli.command
        else {
            panic!("not set");
        };
        assert_eq!(id, "sync-pi-store");
        assert_eq!(version, None);
        assert_eq!(
            action,
            Some(SetAction::Slug {
                slug: "sync-store-api".into(),
                version: Some(3),
            })
        );
    }

    #[test]
    fn body_patches_leave_every_legacy_field_absent() {
        assert_eq!(
            serde_json::to_value(body_patch("## Plan\n".into())).unwrap(),
            serde_json::json!({"body": "## Plan\n"})
        );
    }

    #[test]
    fn validation_refuses_with_every_problem_listed() {
        let config = Config::default();
        let body = "---\nid: old\n---\n# Task: Old\n\n## Log\n\n## Surprise\n";
        let error = validate_body(body, &config).unwrap_err().to_string();
        for problem in [
            "missing required section `## Plan`",
            "missing required section `## Acceptance`",
            "`## Log` is not allowed",
            "unknown `## Surprise` section",
            "starts with YAML frontmatter",
            "`# Task:` title lines are not allowed",
        ] {
            assert!(error.contains(problem), "{error}");
        }
    }

    #[test]
    fn edit_pairs_must_be_present_and_balanced() {
        assert!(edit_pairs(vec![], vec![]).is_err());
        assert!(edit_pairs(vec!["old".into()], vec![]).is_err());
    }

    #[test]
    fn a_conflict_uses_the_current_version_from_the_server() {
        let error = Error::Service(
            "specdev-server: task k7f3 is at version 5; reload it and retry (conflict)".into(),
        );
        let error = conflict_error(error, "k7f3", 3);
        assert_eq!(
            conflict_line(&error),
            Some("k7f3: stale version 3, current is 5; re-read with task show")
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

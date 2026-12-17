//! Pipeline commands for stored tasks. The CLI checks Markdown gates and
//! sends one versioned move at a time; the server owns transition legality,
//! the limit on tasks in progress, file overlaps between them, attempt
//! limits, and history.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::Local;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use specdev_api::pipeline::{self, Position};
use specdev_api::task::{
    ApproveRequest, DeleteReply, DeleteRequest, ListQuery, MAX_COMMENT,
    MoveRequest, ScopeRequest, SetIntent, SetRequest, Stage, Status, Task,
    TaskEvents, TaskList, TaskView,
};

use crate::changelog::{self, CHANGELOG, changelog_entry, has_entry};
use crate::config::Config;
use crate::output::{self, Format, Report};
use crate::service::Client;
use crate::{Error, gate, lock, scope, vcs};

use super::ScopeAction;
use super::cache::TaskClient;
use super::files;
use super::{conflict_error, fetch_task, mutation_task};

const APPROVAL: Position = Position {
    status: Status::Approval,
    stage: None,
};
const DONE: Position = Position {
    status: Status::Done,
    stage: None,
};
const BLOCKED: Position = Position {
    status: Status::Blocked,
    stage: None,
};
const DROPPED: Position = Position {
    status: Status::Dropped,
    stage: None,
};

/// The task-store transport shared by the printing CLI and the TUI worker.
/// Generic calls keep the wire replies intact for CLI reports while letting
/// tests script an in-memory store without a socket or database.
pub(crate) trait StoreClient: TaskClient {
    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String>;
    fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, String>;

    fn tasks(&self, query: &ListQuery) -> Result<TaskList, String> {
        self.get(&super::list_path(query))
    }

    fn task(&self, id: &str) -> Result<Task, String> {
        self.get::<TaskView>(&specdev_api::routes::TASK.replace("{id}", id))
            .map(|view| view.task)
    }

    fn events(&self, id: &str) -> Result<TaskEvents, String> {
        self.get(&specdev_api::routes::TASK_EVENTS.replace("{id}", id))
    }
}

impl StoreClient for Client {
    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        Client::get(self, path).map_err(|error| error.to_string())
    }

    fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, String> {
        Client::post(self, path, body).map_err(|error| error.to_string())
    }
}

pub(crate) fn fetch_stored<C: StoreClient + ?Sized>(
    client: &C,
    id: &str,
) -> Result<Task, String> {
    client.task(id)
}

/// Read, transform, validate, and write a body without printing. One conflict
/// triggers one fresh read and one retry; a second conflict is reported.
pub(crate) fn update_stored_body<C, F>(
    client: &C,
    id: &str,
    expected_version: Option<u64>,
    config: &Config,
    intent: Option<SetIntent>,
    mut change: F,
) -> Result<Task, String>
where
    C: StoreClient + ?Sized,
    F: FnMut(&Task, &mut Option<SetIntent>) -> Result<String, Error>,
{
    let mut task = fetch_stored(client, id)?;
    if let Some(expected) = expected_version
        && expected != task.version
    {
        return Err(
            super::stale_version_error(id, expected, task.version).to_string()
        );
    }
    let mut operation = intent.clone();
    let changed =
        change(&task, &mut operation).map_err(|error| error.to_string())?;
    super::validate_body(&changed, config).map_err(|error| error.to_string())?;
    let path = specdev_api::routes::TASK_SET.replace("{id}", id);
    let request = SetRequest {
        intent: super::body_intent(&task.body, &changed, operation),
        version: task.version,
        patch: super::body_patch(changed),
    };
    let first = client.post::<_, Value>(&path, &request);
    let mut operation = intent;
    let changed = match first {
        Ok(reply) => {
            return mutation_task(&reply).map_err(|error| error.to_string());
        }
        Err(error) if retryable_conflict(&error) => {
            task = fetch_stored(client, id)?;
            change(&task, &mut operation).map_err(|error| {
                Error::Usage(format!(
                    "{error}; task {id} is now at version {}; re-read with task show",
                    task.version
                ))
                .to_string()
            })?
        }
        Err(error) => {
            return Err(
                conflict_error(Error::Service(error), id, task.version).to_string()
            );
        }
    };
    super::validate_body(&changed, config).map_err(|error| error.to_string())?;
    let request = SetRequest {
        intent: super::body_intent(&task.body, &changed, operation),
        version: task.version,
        patch: super::body_patch(changed),
    };
    client
        .post::<_, Value>(&path, &request)
        .map_err(|error| {
            conflict_error(Error::Service(error), id, task.version).to_string()
        })
        .and_then(|reply| mutation_task(&reply).map_err(|error| error.to_string()))
}

pub(crate) fn tick_stored<C: StoreClient + ?Sized>(
    client: &C,
    id: &str,
    version: u64,
    section: &str,
    index: usize,
    checked: bool,
    config: &Config,
) -> Result<Task, String> {
    update_stored_body(client, id, Some(version), config, None, |task, intent| {
        super::tick_body(&task.body, section, index, checked, intent)
    })
}

/// Add a `^^^` remark: `insert` turns a fetched body into the body with the
/// remark. It runs again on the refetched body after a conflict, so it must
/// refuse when its target is gone rather than attach the remark elsewhere.
pub(crate) fn remark_stored<C, F>(
    client: &C,
    id: &str,
    version: u64,
    config: &Config,
    insert: F,
) -> Result<Task, String>
where
    C: StoreClient + ?Sized,
    F: Fn(&str) -> Result<(String, SetIntent), String>,
{
    update_stored_body(client, id, Some(version), config, None, |task, intent| {
        let (changed, remark) = insert(&task.body).map_err(Error::Usage)?;
        *intent = Some(remark);
        Ok(changed)
    })
}

/// Approve the draft the operator read at `version`. A conflict is not
/// retried: approval covers the body that was on screen, not a newer one.
pub(crate) fn approve_stored<C: StoreClient + ?Sized>(
    client: &C,
    id: &str,
    version: u64,
) -> Result<Task, String> {
    let request = ApproveRequest { version };
    client
        .post::<_, Value>(
            &specdev_api::routes::TASK_APPROVE.replace("{id}", id),
            &request,
        )
        .map_err(|error| {
            conflict_error(Error::Service(error), id, version).to_string()
        })
        .and_then(|reply| mutation_task(&reply).map_err(|error| error.to_string()))
}

pub(crate) fn delete_stored<C: StoreClient + ?Sized>(
    client: &C,
    id: &str,
    version: u64,
) -> Result<DeleteReply, String> {
    client
        .post(
            &specdev_api::routes::TASK_DELETE.replace("{id}", id),
            &DeleteRequest { version },
        )
        .map_err(|error| {
            conflict_error(Error::Service(error), id, version).to_string()
        })
}

fn retryable_conflict(message: &str) -> bool {
    message.ends_with(" (conflict)") || message.starts_with(super::CONFLICT_PREFIX)
}

/// Move `id` one step, or walk it to `target`. `overlap` is the reason a
/// start may go ahead although the task's files overlap an in-progress
/// task's; any other refusal is the server's, passed on as it came.
pub(super) fn advance(
    client: &Client,
    id: &str,
    target: Option<&str>,
    overlap: Option<&str>,
    format: Format,
) -> Result<(), Error> {
    let overlap = overlap
        .map(|reason| required_line("--overlap", reason))
        .transpose()?;
    let mut lines = Vec::new();
    let result = advance_inner(client, id, target, overlap, &mut lines);
    match result {
        Ok((task, replies)) => output::emit(
            &WalkReport {
                task,
                replies,
                lines,
            },
            format,
        ),
        Err(error) => {
            flush_text(&lines, format);
            Err(error)
        }
    }
}

fn advance_inner<C: StoreClient + ?Sized>(
    client: &C,
    id: &str,
    target: Option<&str>,
    overlap: Option<&str>,
    lines: &mut Vec<String>,
) -> Result<(Task, Vec<Value>), Error> {
    let target = target.map(parse_target).transpose()?;
    let project = project()?;
    let mut task = fetch_stored(client, id).map_err(Error::Service)?;
    let mut from = position(&task);
    // Every move out of `ready` begins with a start, so only another
    // position leaves a reason unused.
    if overlap.is_some() && from.status != Status::Ready {
        super::warn(&format!(
            "--overlap goes with a start (ready → in-progress); `{id}` is `{from}`, so the reason was not sent"
        ));
    }
    let steps = advance_steps(id, from, target)?;
    let walking = steps.len() > 1;
    let mut replies = Vec::with_capacity(steps.len());
    for to in steps {
        check_step(id, &task.body, from, to, walking, task.approved)?;
        let why = MoveWhy {
            overlap,
            ..MoveWhy::default()
        };
        match send_move(client, &task, from, to, &project, why) {
            Ok(moved) => {
                push_step(lines, &moved);
                replies.push(moved.reply);
                task = moved.task;
                from = to;
            }
            Err(error) => return Err(conflict_error(error, id, task.version)),
        }
    }
    Ok((task, replies))
}

/// Plan a direct legal move or a forward walk. A walk never leaves draft and
/// never takes a decision branch such as verify → fix.
pub(super) fn advance_steps(
    id: &str,
    from: Position,
    target: Option<Position>,
) -> Result<Vec<Position>, Error> {
    let to = match target {
        Some(to) => to,
        None => pipeline::next(from).ok_or_else(|| {
            Error::Usage(format!(
                "`{id}` is `{from}`; choose where it goes with --to (legal: {})",
                listed(&pipeline::targets(from))
            ))
        })?,
    };
    if pipeline::is_legal(from, to) {
        return Ok(vec![to]);
    }
    path(from, to).ok_or_else(|| {
        Error::Usage(format!(
            "`{id}` can't move from `{from}` to `{to}` (legal: {}; later stages on the way are walked to, except out of draft)",
            listed(&pipeline::targets(from))
        ))
    })
}

/// The happy-path steps from `from` to a later `to`, inclusive. Draft
/// approval is a separate human step, so no walk starts in draft.
pub(super) fn path(from: Position, to: Position) -> Option<Vec<Position>> {
    if from.status == Status::Draft {
        return None;
    }
    let mut steps = Vec::new();
    let mut at = from;
    while let Some(step) = pipeline::next(at) {
        steps.push(step);
        if step == to {
            return Some(steps);
        }
        at = step;
    }
    None
}

pub(super) fn parse_target(value: &str) -> Result<Position, Error> {
    let target = if let Ok(stage) = value.parse::<Stage>() {
        Position {
            status: Status::InProgress,
            stage: Some(stage),
        }
    } else {
        value.parse::<Position>().map_err(|error| {
            Error::Usage(format!("invalid move target: {error}"))
        })?
    };
    match target {
        BLOCKED => Err(Error::Usage(
            "use `specdev task block <id> --reason \"...\"` to block a task".into(),
        )),
        DONE => Err(Error::Usage(
            "finish an accepted task with `specdev task done <id>`".into(),
        )),
        DROPPED => Err(Error::Usage(
            "close a task that won't be done with `specdev task drop <id> --reason \"...\"`".into(),
        )),
        Position {
            status: Status::InProgress,
            stage: None,
        } => Err(Error::Usage(
            "`in-progress` needs a stage: implement, verify, review, or fix".into(),
        )),
        Position {
            stage: Some(_),
            status,
        } if status != Status::InProgress => Err(Error::Usage(format!(
            "`{value}`: only in-progress has a stage"
        ))),
        _ => Ok(target),
    }
}

fn check_step(
    id: &str,
    body: &str,
    from: Position,
    to: Position,
    walking: bool,
    approved: bool,
) -> Result<(), Error> {
    gate::check_move(
        body,
        (from.status, from.stage),
        (to.status, to.stage),
        approved,
    )
    .map_err(|error| {
        let message = error.message;
        if walking {
            Error::Usage(format!("{id}: stopped at `{from} → {to}`: {message}"))
        } else {
            Error::Usage(format!("{id}: {message}"))
        }
    })
}

pub(super) fn block(
    client: &Client,
    id: &str,
    reason: &str,
    format: Format,
) -> Result<(), Error> {
    let reason = required_line("--reason", reason)?;
    let task = fetch_task(client, id)?;
    let from = position(&task);
    let project = project()?;
    let moved = send_move(
        client,
        &task,
        from,
        BLOCKED,
        &project,
        MoveWhy {
            reason: Some(reason),
            ..MoveWhy::default()
        },
    )?;
    let line = step_line(&moved);
    output::emit(&ActionReport::new(moved.reply, line)?, format)
}

pub(super) fn approve(
    client: &Client,
    id: &str,
    format: Format,
) -> Result<(), Error> {
    let task = fetch_task(client, id)?;
    let request = ApproveRequest {
        version: task.version,
    };
    let reply: Value = client
        .post(
            &specdev_api::routes::TASK_APPROVE.replace("{id}", id),
            &request,
        )
        .map_err(|error| conflict_error(error, id, task.version))?;
    let changed = mutation_task(&reply)?;
    let line = format!("{} v{}: draft approved", changed.id, changed.version);
    output::emit(&ActionReport::new(reply, line)?, format)
}

pub(super) fn scope(
    client: &Client,
    id: &str,
    action: ScopeAction,
    format: Format,
) -> Result<(), Error> {
    let (paths, remove, reason) = match action {
        ScopeAction::Add { paths, reason } => (paths, false, reason),
        ScopeAction::Rm { paths, reason } => (paths, true, reason),
    };
    let paths = paths
        .iter()
        .map(|path| scope_path(path).map(str::to_string))
        .collect::<Result<Vec<_>, _>>()?;
    let reason = required_line("--reason", &reason)?;
    let task = fetch_task(client, id)?;
    let (add, remove_paths) = if remove {
        (Vec::new(), paths)
    } else {
        (paths, Vec::new())
    };
    let request = ScopeRequest {
        version: task.version,
        add,
        remove: remove_paths,
        reason: reason.to_string(),
    };
    let reply: Value = client
        .post(
            &specdev_api::routes::TASK_SCOPE.replace("{id}", id),
            &request,
        )
        .map_err(|error| conflict_error(error, id, task.version))?;
    let changed = mutation_task(&reply)?;
    // The scope decides the task's files; the store's copy follows the change.
    if let Some(warning) = files::sync_at(client, &changed) {
        super::warn(&warning);
    }
    let verb = if remove { "rm" } else { "add" };
    let paths = if remove {
        request.remove.join(", ")
    } else {
        request.add.join(", ")
    };
    let line = format!("{} v{}: scope {verb} {paths}", changed.id, changed.version);
    output::emit(&ActionReport::new(reply, line)?, format)
}

pub(super) fn drop(
    client: &Client,
    ids: &[String],
    reason: &str,
    dry_run: bool,
    format: Format,
) -> Result<(), Error> {
    let reason = required_line("--reason", reason)?;
    let mut lines = Vec::new();
    let result = drop_inner(client, ids, reason, dry_run, &mut lines);
    match result {
        Ok(report) => output::emit(&report, format),
        Err(error) => {
            flush_text(&lines, format);
            Err(error)
        }
    }
}

fn drop_inner(
    client: &Client,
    ids: &[String],
    reason: &str,
    dry_run: bool,
    lines: &mut Vec<String>,
) -> Result<BatchReport, Error> {
    let mut prepared = Vec::new();
    let mut blockers = Vec::new();
    for id in ids {
        match fetch_task(client, id) {
            Ok(task) if prepared.iter().any(|item: &Task| item.id == task.id) => {
                blockers.push(format!("`{}` is listed twice", task.id));
            }
            Ok(task) if !can_drop(position(&task).status) => {
                blockers.push(format!(
                    "`{}` is `{}`; it can't be dropped",
                    task.id,
                    position(&task)
                ));
            }
            Ok(task) => prepared.push(task),
            Err(error) => blockers.push(error.to_string()),
        }
    }
    refuse_batch(ids, "dropped", blockers)?;
    if dry_run {
        lines.push("Dry run: nothing written. Would drop:".into());
        for task in &prepared {
            lines.push(format!("{} — {} → dropped", task.id, position(task)));
        }
        return Ok(BatchReport {
            dry_run,
            tasks: prepared,
            replies: Vec::new(),
            lines: std::mem::take(lines),
            changelog: None,
        });
    }

    let project = project()?;
    let mut tasks = Vec::with_capacity(prepared.len());
    let mut replies = Vec::with_capacity(prepared.len());
    for task in prepared {
        let from = position(&task);
        let moved = send_move(
            client,
            &task,
            from,
            DROPPED,
            &project,
            MoveWhy {
                reason: Some(reason),
                ..MoveWhy::default()
            },
        )?;
        push_step(lines, &moved);
        replies.push(moved.reply);
        tasks.push(moved.task);
    }
    Ok(BatchReport {
        dry_run,
        tasks,
        replies,
        lines: std::mem::take(lines),
        changelog: None,
    })
}

pub(super) fn done(
    client: &Client,
    ids: &[String],
    dry_run: bool,
    format: Format,
) -> Result<(), Error> {
    let mut lines = Vec::new();
    let result = done_inner(client, ids, dry_run, &mut lines);
    match result {
        Ok(report) => output::emit(&report, format),
        Err(error) => {
            flush_text(&lines, format);
            Err(error)
        }
    }
}

struct Closing {
    task: Task,
    from: Position,
    steps: Vec<Position>,
    entry: String,
    already_done: bool,
}

fn done_inner(
    client: &Client,
    ids: &[String],
    dry_run: bool,
    lines: &mut Vec<String>,
) -> Result<BatchReport, Error> {
    let project = project()?;
    let mut closing = Vec::new();
    let mut blockers = Vec::new();
    for id in ids {
        match prepare_close(client, id) {
            Ok(item)
                if closing
                    .iter()
                    .any(|other: &Closing| other.task.id == item.task.id) =>
            {
                blockers.push(format!("`{}` is listed twice", item.task.id));
            }
            Ok(item) => closing.push(item),
            Err(error) => blockers.push(error.to_string()),
        }
    }
    refuse_batch(ids, "closed", blockers)?;

    if dry_run {
        lines.push("Dry run: nothing written. Would close:".into());
        for item in &closing {
            let via = if item.steps.is_empty() {
                String::new()
            } else {
                format!(
                    " (via {})",
                    item.steps
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            lines.push(format!("{} — {} → done{via}", item.task.id, item.from));
        }
        lines.push(format!("Would update {CHANGELOG}"));
        return Ok(BatchReport {
            dry_run,
            tasks: closing.into_iter().map(|item| item.task).collect(),
            replies: Vec::new(),
            lines: std::mem::take(lines),
            changelog: Some(CHANGELOG.into()),
        });
    }

    let changelog_path = project.root.join(CHANGELOG);
    let mut changelog = if changelog_path.exists() {
        fs::read_to_string(&changelog_path)?
    } else {
        "# Changelog\n".into()
    };
    let mut tasks = Vec::with_capacity(closing.len());
    let mut replies = Vec::new();
    for item in closing {
        let mut task = item.task;
        let mut from = item.from;
        let walking = item.steps.len() > 1;
        for to in item.steps {
            check_step(&task.id, &task.body, from, to, walking, task.approved)?;
            let moved =
                send_move(client, &task, from, to, &project, MoveWhy::default())?;
            push_step(lines, &moved);
            replies.push(moved.reply);
            task = moved.task;
            from = to;
        }
        if !item.already_done {
            gate::check_done(&task.body).map_err(|error| {
                Error::Usage(format!("{}: {}", task.id, error.message))
            })?;
            let moved =
                send_move(client, &task, from, DONE, &project, MoveWhy::default())?;
            push_step(lines, &moved);
            replies.push(moved.reply);
            task = moved.task;
        }
        // The server accepted the close (or had already accepted it). Only
        // now may the local changelog be changed.
        if !has_entry(&changelog, &task.id) {
            changelog = changelog::insert_entry(&changelog, &item.entry);
            lock::write_atomic(&changelog_path, changelog.as_bytes())?;
        }
        tasks.push(task);
    }
    lines.push(format!("Updated {CHANGELOG}"));
    Ok(BatchReport {
        dry_run,
        tasks,
        replies,
        lines: std::mem::take(lines),
        changelog: Some(changelog_path.display().to_string()),
    })
}

fn close_steps(id: &str, from: Position) -> Result<(Vec<Position>, bool), Error> {
    if from.status == Status::Done {
        return Ok((Vec::new(), true));
    }
    if from.status == Status::Approval {
        return Ok((Vec::new(), false));
    }
    if matches!(from.status, Status::Ready | Status::InProgress) {
        let steps = path(from, APPROVAL).ok_or_else(|| {
            Error::Usage(format!(
                "`{id}` is `{from}`; only ready or in-progress tasks walk to done (draft and blocked moves are the user's)"
            ))
        })?;
        return Ok((steps, false));
    }
    Err(Error::Usage(format!(
        "`{id}` is `{from}`; only ready, in-progress, approval, or done tasks can close"
    )))
}

fn prepare_close(client: &Client, id: &str) -> Result<Closing, Error> {
    let task = fetch_task(client, id)?;
    let from = position(&task);
    let (steps, already_done) = close_steps(id, from)?;
    for (index, &to) in steps.iter().enumerate() {
        check_step(
            id,
            &task.body,
            if index == 0 { from } else { steps[index - 1] },
            to,
            steps.len() > 1,
            task.approved,
        )?;
    }
    gate::check_done(&task.body)
        .map_err(|error| Error::Usage(format!("{id}: {}", error.message)))?;
    let summary = gate::summary(&task.body).expect("check_done requires a summary");
    let entry = changelog_entry(
        Local::now().date_naive(),
        &task.title,
        &summary,
        &task.id,
        task.source.as_deref(),
    );
    Ok(Closing {
        task,
        from,
        steps,
        entry,
        already_done,
    })
}

fn refuse_batch(
    ids: &[String],
    verb: &str,
    blockers: Vec<String>,
) -> Result<(), Error> {
    if blockers.is_empty() {
        return Ok(());
    }
    let what = if ids.len() > 1 {
        format!("nothing {verb}; fix these first:\n")
    } else {
        String::new()
    };
    Err(Error::Usage(format!("{what}{}", blockers.join("\n"))))
}

struct Moved {
    task: Task,
    reply: Value,
    from: Position,
    note: Option<String>,
}

/// The reasons a move carries, when the route takes one.
#[derive(Default)]
struct MoveWhy<'a> {
    /// Why the task is being blocked or dropped.
    reason: Option<&'a str>,
    /// Why a start may go ahead although the task's files overlap an
    /// in-progress task's.
    overlap: Option<&'a str>,
}

struct ProjectContext {
    root: PathBuf,
    config: Config,
}

/// Send one move. A start (ready → in-progress) goes with what the server
/// needs to judge it: the files the task's scope resolves to now (synced
/// first, since the overlap check reads them), the project's limit on tasks
/// in progress, the files already dirty, and optionally the reason the
/// start may go ahead despite an overlap.
fn send_move<C: StoreClient + ?Sized>(
    client: &C,
    task: &Task,
    from: Position,
    to: Position,
    project: &ProjectContext,
    why: MoveWhy,
) -> Result<Moved, Error> {
    let starting = from.status == Status::Ready && to.status == Status::InProgress;
    if starting
        && let Err(error) =
            files::sync(client, &files::Repo::list(&project.root), task)
    {
        match error {
            // The server must not judge an overlap on a stale set.
            files::SyncError::Refused(message) => {
                return Err(Error::Service(message));
            }
            unresolved => super::warn(&unresolved.warning(&task.id)),
        }
    }
    let baseline = if starting {
        baseline(&project.root, task, &project.config)
    } else {
        None
    };
    let max_attempts =
        if from.stage == Some(Stage::Verify) && to.stage == Some(Stage::Fix) {
            Some(project.config.pipeline.max_attempts)
        } else {
            None
        };
    let note = baseline.as_ref().map(|files| {
        format!(
            "baseline: {} file(s) already changed outside the scope; ignored until edited again",
            files.len()
        )
    });
    let request = MoveRequest {
        version: task.version,
        status: to.status,
        stage: to.stage,
        reason: why.reason.map(str::to_string),
        max_attempts,
        baseline,
        max_in_progress: starting
            .then_some(project.config.pipeline.max_in_progress),
        overlap_reason: if starting {
            why.overlap.map(str::to_string)
        } else {
            None
        },
    };
    let reply: Value = client
        .post(
            &specdev_api::routes::TASK_MOVE.replace("{id}", &task.id),
            &request,
        )
        .map_err(|error| {
            conflict_error(Error::Service(error), &task.id, task.version)
        })?;
    let task = mutation_task(&reply)?;
    let from = reply
        .get("from")
        .and_then(Value::as_str)
        .and_then(|value| value.parse().ok())
        .unwrap_or(from);
    let note = if from.stage == Some(Stage::Verify)
        && to.stage == Some(Stage::Fix)
        && task.status == Status::Blocked
    {
        let reason = task
            .blocked_reason
            .as_deref()
            .unwrap_or("repair budget exhausted");
        Some(format!(
            "not moved to fix: {reason}. The task is blocked; the human decides what happens next."
        ))
    } else {
        note
    };
    Ok(Moved {
        task,
        reply,
        from,
        note,
    })
}

fn push_step(lines: &mut Vec<String>, moved: &Moved) {
    lines.push(step_line(moved));
    if let Some(note) = &moved.note {
        lines.push(format!("Note: {note}"));
    }
}

fn step_line(moved: &Moved) -> String {
    format!(
        "{} v{}: {} → {}",
        moved.task.id,
        moved.task.version,
        moved.from,
        position(&moved.task)
    )
}

/// Changed files outside this task's scope when it enters in-progress. The
/// server stores paths; fingerprints are used only to ensure git can read the
/// selected files, matching the stored pipeline's baseline behavior.
fn baseline(root: &Path, task: &Task, config: &Config) -> Option<Vec<String>> {
    let vcs::Changes::Files(changed) = vcs::changed_files(root, false) else {
        return None;
    };
    let foreign = foreign_paths(changed, task, config);
    if foreign.is_empty() {
        return None;
    }
    vcs::fingerprints(root, &foreign)
        .ok()
        .map(|files| files.into_iter().map(|(path, _)| path).collect())
}

fn foreign_paths(
    changed: Vec<String>,
    task: &Task,
    config: &Config,
) -> Vec<String> {
    changed
        .into_iter()
        .filter(|path| {
            !scope::specdev_owned(path)
                && !path.contains(", ")
                && !config
                    .scope
                    .always_allowed
                    .iter()
                    .any(|entry| scope::covers(entry, path))
                && !task.scope.iter().any(|entry| scope::covers(entry, path))
        })
        .collect()
}

fn can_drop(status: Status) -> bool {
    matches!(
        status,
        Status::Draft
            | Status::Ready
            | Status::InProgress
            | Status::Approval
            | Status::Blocked
    )
}

pub(super) fn position(task: &Task) -> Position {
    Position {
        status: task.status,
        stage: task.stage,
    }
}

fn project() -> Result<ProjectContext, Error> {
    let root = crate::trust::project_root()?;
    let config = Config::load(&root)?;
    Ok(project_at(&root, config))
}

fn project_at(root: &Path, config: Config) -> ProjectContext {
    ProjectContext {
        root: root.to_path_buf(),
        config,
    }
}

fn listed(positions: &[Position]) -> String {
    if positions.is_empty() {
        "none".into()
    } else {
        positions
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn required_line<'a>(what: &str, value: &'a str) -> Result<&'a str, Error> {
    let value = value.trim();
    if value.is_empty() {
        return Err(Error::Usage(format!("{what} must not be empty")));
    }
    if value.contains(['\n', '\r']) {
        return Err(Error::Usage(format!("{what} must be a single line")));
    }
    let chars = value.chars().count();
    if chars > MAX_COMMENT {
        return Err(Error::Usage(format!(
            "{what} is {chars} characters; the maximum is {MAX_COMMENT}"
        )));
    }
    Ok(value)
}

fn scope_path(path: &str) -> Result<&str, Error> {
    let path = required_line("path", path)?;
    if path.contains(", ") || path.contains(" — ") {
        return Err(Error::Usage(
            "scope paths can't contain `, ` or ` — `".into(),
        ));
    }
    Ok(path)
}

fn flush_text(lines: &[String], format: Format) {
    if format == Format::Text {
        for line in lines {
            println!("{line}");
        }
    }
}

#[derive(Serialize)]
struct ActionReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    line: String,
}

impl ActionReport {
    fn new(reply: Value, line: String) -> Result<Self, Error> {
        mutation_task(&reply)?;
        Ok(Self { reply, line })
    }
}

impl Report for ActionReport {
    fn text(&self) -> String {
        self.line.clone()
    }
}

#[derive(Serialize)]
struct WalkReport {
    task: Task,
    replies: Vec<Value>,
    #[serde(skip)]
    lines: Vec<String>,
}

impl Report for WalkReport {
    fn text(&self) -> String {
        self.lines.join("\n")
    }
}

#[derive(Serialize)]
struct BatchReport {
    dry_run: bool,
    tasks: Vec<Task>,
    replies: Vec<Value>,
    #[serde(skip)]
    lines: Vec<String>,
    changelog: Option<String>,
}

impl Report for BatchReport {
    fn text(&self) -> String {
        self.lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(value: &str) -> Position {
        value.parse().unwrap()
    }

    fn task(status: &str, body: &str) -> Task {
        let position = pos(status);
        Task {
            id: "k7f3".into(),
            project: "p".into(),
            slug: None,
            title: "Ship task commands".into(),
            kind: specdev_api::task::Kind::Feature,
            status: position.status,
            stage: position.stage,
            priority: specdev_api::task::Priority::P2,
            risk: specdev_api::task::Risk::Safe,
            grade: None,
            labels: Vec::new(),
            assignee: None,
            parent: None,
            source: Some("gh-12".into()),
            scope: vec!["src".into()],
            body: body.into(),
            goal: String::new(),
            plan: String::new(),
            acceptance: String::new(),
            review: String::new(),
            summary: String::new(),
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

    fn show(steps: &[Position]) -> Vec<String> {
        steps.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn advance_plans_one_default_step_a_direct_move_or_a_forward_walk() {
        assert_eq!(
            show(&advance_steps("k7f3", pos("ready"), None).unwrap()),
            ["in-progress/implement"]
        );
        assert_eq!(
            show(
                &advance_steps(
                    "k7f3",
                    pos("in-progress/verify"),
                    Some(pos("in-progress/fix"))
                )
                .unwrap()
            ),
            ["in-progress/fix"]
        );
        assert_eq!(
            show(
                &advance_steps("k7f3", pos("ready"), Some(pos("approval")))
                    .unwrap()
            ),
            [
                "in-progress/implement",
                "in-progress/verify",
                "in-progress/review",
                "approval"
            ]
        );
        let error = advance_steps("k7f3", pos("draft"), Some(pos("approval")))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("can't move from `draft` to `approval`"),
            "{error}"
        );
        assert!(advance_steps("k7f3", pos("approval"), None).is_err());
    }

    #[test]
    fn targets_accept_stage_shorthand_and_refuse_decision_commands() {
        assert_eq!(parse_target("verify").unwrap(), pos("in-progress/verify"));
        assert_eq!(parse_target("ready").unwrap(), pos("ready"));
        for (target, command) in [
            ("blocked", "task block"),
            ("done", "task done"),
            ("dropped", "task drop"),
        ] {
            let error = parse_target(target).unwrap_err().to_string();
            assert!(error.contains(command), "{error}");
        }
        assert!(parse_target("in-progress").is_err());
        assert!(parse_target("ready/review").is_err());
    }

    #[test]
    fn a_walk_refusal_names_the_gate_and_the_step_that_stopped_it() {
        let body = "## Plan\n\n- [x] implement\n\n## Acceptance\n\n- [ ] test\n";
        let task = task("in-progress/implement", body);
        let steps = advance_steps(&task.id, position(&task), Some(pos("approval")))
            .unwrap();
        check_step(
            &task.id,
            &task.body,
            pos("in-progress/implement"),
            steps[0],
            true,
            true,
        )
        .unwrap();
        assert_eq!(
            check_step(
                &task.id,
                &task.body,
                pos("in-progress/verify"),
                pos("in-progress/review"),
                true,
                true,
            )
            .unwrap_err()
            .to_string(),
            "k7f3: stopped at `in-progress/verify → in-progress/review`: 1 of 1 `## Acceptance` items unticked; tick them with `specdev task tick <id>` first"
        );
        let direct = check_step(
            &task.id,
            &task.body,
            pos("in-progress/verify"),
            pos("in-progress/review"),
            false,
            true,
        )
        .unwrap_err()
        .to_string();
        assert!(!direct.contains("stopped at"), "{direct}");
    }

    #[test]
    fn draft_walks_are_refused_and_done_only_walks_from_open_work() {
        assert!(path(pos("draft"), pos("ready")).is_none());
        assert!(
            path(pos("in-progress/review"), pos("in-progress/verify")).is_none()
        );
        let error = close_steps("k7f3", pos("draft")).unwrap_err().to_string();
        assert!(
            error.contains("only ready, in-progress, approval, or done"),
            "{error}"
        );
        assert_eq!(
            show(&close_steps("k7f3", pos("ready")).unwrap().0),
            [
                "in-progress/implement",
                "in-progress/verify",
                "in-progress/review",
                "approval"
            ]
        );
        assert!(close_steps("k7f3", pos("approval")).unwrap().0.is_empty());
        assert!(close_steps("k7f3", pos("done")).unwrap().1);
    }

    #[test]
    fn reasons_are_nonempty_single_lines_within_the_comment_limit() {
        assert_eq!(required_line("--reason", "  waiting  ").unwrap(), "waiting");
        assert!(required_line("--reason", " \n").is_err());
        assert!(required_line("--reason", "one\ntwo").is_err());
        let error = required_line("--reason", &"é".repeat(MAX_COMMENT + 1))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("maximum is {MAX_COMMENT}")),
            "{error}"
        );
    }

    #[test]
    fn baseline_excludes_scope_always_allowed_and_specdev_owned_paths() {
        let config = Config::default();
        let task = task("ready", "");
        let foreign = foreign_paths(
            vec![
                "src/owned.rs".into(),
                "specs/overview.md".into(),
                "Cargo.lock".into(),
                "other.rs".into(),
                "comma, path.rs".into(),
            ],
            &task,
            &config,
        );
        assert_eq!(foreign, ["Cargo.lock", "other.rs"]);
    }

    #[test]
    fn changelog_entries_keep_the_established_format() {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let entry =
            changelog_entry(date, "Ship tasks", "Shipped.", "k7f3", Some("gh-12"));
        assert_eq!(
            entry,
            "## 2026-11-28 — Ship tasks\n\n- Shipped.\n- Task `k7f3`; source: gh-12\n"
        );
        assert!(has_entry("# Changelog\n\n- Task `k7f3`\n", "k7f3"));
        assert!(!has_entry("# Changelog\n", "k7f3"));
    }

    #[test]
    fn action_json_keeps_the_server_reply() {
        let reply = serde_json::json!({"task": task("draft", ""), "event": {"kind": "draft-approved"}});
        let report = ActionReport::new(reply.clone(), "approved".into()).unwrap();
        assert_eq!(report.text(), "approved");
        assert_eq!(serde_json::to_value(report).unwrap(), reply);
    }

    #[test]
    fn changelog_insertion_keeps_existing_entries() {
        let old = "# Changelog\n\n## 2026-11-27 — older\n\n- old\n";
        let entry = "## 2026-11-28 — newer\n\n- new\n";
        let changed = changelog::insert_entry(old, entry);
        assert_eq!(
            changed,
            "# Changelog\n\n## 2026-11-28 — newer\n\n- new\n\n## 2026-11-27 — older\n\n- old\n"
        );
    }
}

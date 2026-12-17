//! The server's telemetry events: one `server.request` event per request
//! and one per mail or task operation, as lines of the JSONL files the CLI
//! writes to too ([`specdev_api::event`]). They are statistics for finding
//! bottlenecks; nothing reads them to decide behaviour, so a write that
//! fails is a warning and never changes a response.
//!
//! Every event of one request shares what the request is: its `request` id
//! (the CLI's `specdev-request` header, so the server's lines join the CLI
//! call they serve), its session, its actor, and its project. [`Trace`]
//! holds that much: the `log` middleware of [`crate::http`] makes one per
//! request, and the mail and task routes write through it. A body or a subject
//! reaches a line as its length only, and text that isn't shaped like an id
//! or a name stays out.

use std::sync::Arc;
use std::time::Instant;

use axum::http::HeaderMap;
use specdev_api::calllog;
use specdev_api::event::{self, Data, Envelope, Outcome, Source};
use specdev_api::routes::{self, Message, ThreadDetail, ThreadList};
use specdev_api::task::{
    ApproveRequest, CommentRequest, LinkRequest, MoveRequest, NewTask,
    ScopeRequest, SetRequest, Status, Task, TaskEvent, valid_task_id,
};
use specdev_api::trust;
use specdev_api::{AGENT_HEADER, ROOT_HEADER};

use crate::mail::{MailError, NewThread, Post, Posted};
use crate::task::{TaskError, patch_fields, position};

/// Where the events of a request go.
type Sink = Arc<dyn Fn(&Envelope) + Send + Sync>;

/// What every event of one request shares, and where its events go.
#[derive(Clone)]
pub struct Trace {
    request: String,
    session: String,
    actor: String,
    project: Option<event::Project>,
    /// False when the event log is off: nothing is written or built.
    on: bool,
    sink: Sink,
}

/// When something that gets an event started: its wall-clock time, for the
/// event's `id` and `at`, and a clock for its `ms`.
#[derive(Debug, Clone, Copy)]
pub struct Mark {
    at: u64,
    started: Instant,
}

impl Mark {
    /// Milliseconds since the mark.
    pub fn elapsed(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
}

/// Why something ended badly: what the client was answered. The error text
/// is left out on purpose, since it echoes what the request said.
#[derive(Debug, Clone)]
pub struct Failure {
    /// The HTTP status.
    pub status: u16,
    /// Its error code (`specdev_api::routes::code`).
    pub code: &'static str,
}

impl Failure {
    pub fn outcome(&self) -> Outcome {
        outcome(self.status)
    }
}

/// How a status ended: a 4xx is a rule saying no, a 5xx something breaking.
fn outcome(status: u16) -> Outcome {
    match status {
        400..=499 => Outcome::Refused,
        500.. => Outcome::Error,
        _ => Outcome::Ok,
    }
}

impl Trace {
    /// The trace of a request, from its headers, writing to the log files.
    pub fn start(headers: &HeaderMap) -> Self {
        let root = header(headers, ROOT_HEADER);
        Self {
            request: header(headers, calllog::REQUEST_HEADER)
                .filter(|id| event::valid_request_id(id))
                .unwrap_or_else(event::request_id),
            session: header(headers, calllog::SESSION_HEADER)
                .or(root.clone())
                .unwrap_or_default(),
            actor: header(headers, AGENT_HEADER)
                .filter(|name| routes::valid_agent(name))
                .unwrap_or_else(|| event::OPERATOR.to_string()),
            project: root.as_deref().and_then(project),
            on: true,
            sink: Arc::new(append),
        }
    }

    /// The trace for when the event log is off: it writes nothing and
    /// builds no event.
    pub fn silent() -> Self {
        Self {
            request: String::new(),
            session: String::new(),
            actor: event::OPERATOR.into(),
            project: None,
            on: false,
            sink: Arc::new(|_| {}),
        }
    }

    /// The start of a request, or of an operation inside it.
    pub fn mark(&self) -> Mark {
        Mark {
            at: calllog::now_ms(),
            started: Instant::now(),
        }
    }

    /// Append the event of a whole request. `code` is the error code the
    /// client was answered with; the error text and the body stay out.
    pub fn request(
        &self,
        mark: Mark,
        method: &str,
        path: &str,
        status: u16,
        body_bytes: Option<usize>,
        code: Option<&str>,
    ) {
        // A failure always says so, with its code when the body named one.
        let mut summary = format!("{method} {path}");
        if outcome(status) != Outcome::Ok {
            summary.push_str(&format!(" → {status}"));
            if let Some(code) = code {
                summary.push(' ');
                summary.push_str(code);
            }
        }
        let data = Data::ServerRequest(event::ServerRequest {
            method: method.into(),
            path: path.into(),
            status,
            body_bytes,
        });
        self.append(self.event(
            mark,
            data,
            summary,
            outcome(status),
            code.map(str::to_string),
        ));
    }

    /// Run a mail operation and append its event: `data` from the
    /// operation's result, the outcome from its error.
    pub async fn recorded<T, E>(
        &self,
        operation: impl Future<Output = Result<T, E>>,
        data: impl FnOnce(&Result<T, E>) -> Data,
    ) -> Result<T, E>
    where
        Failure: for<'a> From<&'a E>,
    {
        let mark = self.mark();
        let result = operation.await;
        if self.on {
            let failure = result.as_ref().err().map(Failure::from);
            let data = data(&result);
            let (outcome, error_code) = match &failure {
                Some(failure) => {
                    (failure.outcome(), Some(failure.code.to_string()))
                }
                None => (Outcome::Ok, None),
            };
            let mut summary = head(&self.actor, &data);
            if let Some(failure) = &failure {
                // The code, not the error text: that echoes the request.
                summary.push_str(" → ");
                summary.push_str(failure.code);
            }
            self.append(self.event(mark, data, summary, outcome, error_code));
        }
        result
    }

    /// The event of something that started at `mark` and ended now.
    fn event(
        &self,
        mark: Mark,
        data: Data,
        summary: String,
        outcome: Outcome,
        error_code: Option<String>,
    ) -> Envelope {
        Envelope {
            actor: self.actor.clone(),
            session: self.session.clone(),
            project: self.project.clone(),
            request: self.request.clone(),
            outcome,
            error_code,
            ms: mark.elapsed(),
            summary,
            ..Envelope::new(mark.at, Source::Server, data)
        }
    }

    fn append(&self, event: Envelope) {
        (self.sink)(&event);
    }

    /// A trace for tests of the routes: of `actor` in `project`, serving
    /// `request`, keeping its events in `events`.
    #[cfg(test)]
    pub(crate) fn captured(
        actor: &str,
        request: &str,
        project: Option<event::Project>,
        events: Arc<std::sync::Mutex<Vec<Envelope>>>,
    ) -> Self {
        Self {
            request: request.into(),
            session: actor.into(),
            actor: actor.into(),
            project,
            on: true,
            sink: keeping(events),
        }
    }
}

/// A sink that keeps every event it is given.
#[cfg(test)]
fn keeping(events: Arc<std::sync::Mutex<Vec<Envelope>>>) -> Sink {
    Arc::new(move |event| events.lock().unwrap().push(event.clone()))
}

/// The `data` of a `mail.create_thread` event.
pub(crate) fn created(
    new: &NewThread,
    result: &Result<Message, MailError>,
) -> Data {
    let (thread, message) = match result {
        Ok(first) => (first.thread.clone(), first.id.clone()),
        Err(_) => (String::new(), String::new()),
    };
    Data::MailCreateThread(event::MailCreateThread {
        thread,
        message,
        kind: new.kind,
        body_chars: new.body.chars().count(),
        to: agent(&new.to),
        subject_chars: new.subject.chars().count(),
    })
}

/// The `data` of a `mail.post` event.
pub(crate) fn posted(post: &Post, result: &Result<Posted, MailError>) -> Data {
    let (message, reply_to, added) = match result {
        Ok(posted) => (
            posted.message.id.clone(),
            posted.message.reply_to.clone(),
            posted.added.iter().cloned().collect(),
        ),
        Err(_) => (
            String::new(),
            post.reply_to
                .as_deref()
                .and_then(|reply| mail_id('m', reply)),
            Vec::new(),
        ),
    };
    Data::MailPost(event::MailPost {
        thread: mail_id('t', &post.thread).unwrap_or_default(),
        message,
        kind: post.kind,
        body_chars: post.body.chars().count(),
        to: agent(&post.to),
        reply_to,
        added,
    })
}

/// The `data` of a `mail.mark_seen` event.
pub(crate) fn seen(thread: &str, through: i64) -> Data {
    Data::MailMarkSeen(event::MailMarkSeen {
        thread: mail_id('t', thread).unwrap_or_default(),
        through,
    })
}

/// The `data` of a `mail.list_threads` event.
pub(crate) fn listed(result: &Result<ThreadList, MailError>) -> Data {
    Data::MailListThreads(event::MailListThreads {
        threads: result.as_ref().map_or(0, |list| list.threads.len()),
    })
}

/// The `data` of a `mail.read_thread` event.
pub(crate) fn read(thread: &str, result: &Result<ThreadDetail, MailError>) -> Data {
    Data::MailReadThread(event::MailReadThread {
        thread: mail_id('t', thread).unwrap_or_default(),
        messages: result.as_ref().map_or(0, |detail| detail.messages.len()),
    })
}

/// The `data` of a `mail.close` event.
pub(crate) fn closed(thread: &str) -> Data {
    Data::MailClose(event::MailClose {
        thread: mail_id('t', thread).unwrap_or_default(),
    })
}

/// The `data` of a `task.create` event.
pub(crate) fn task_created(
    new: &NewTask,
    result: &Result<Task, TaskError>,
) -> Data {
    Data::TaskCreate(event::TaskCreate {
        task: result
            .as_ref()
            .ok()
            .map(|task| task_id(&task.id))
            .unwrap_or_default(),
        title_chars: new.title.chars().count(),
    })
}

/// The `data` of a `task.set` event.
pub(crate) fn task_set(
    id: &str,
    request: &SetRequest,
    result: &Result<Task, TaskError>,
) -> Data {
    let version = result
        .as_ref()
        .ok()
        .map(|task| task.version)
        .unwrap_or(request.version);
    Data::TaskSet(event::TaskSet {
        task: task_id(id),
        version,
        fields: patch_fields(&request.patch),
    })
}

/// The `data` of a `task.approve` event.
pub(crate) fn task_approve(
    id: &str,
    request: &ApproveRequest,
    result: &Result<Task, TaskError>,
) -> Data {
    let version = result
        .as_ref()
        .ok()
        .map(|task| task.version)
        .unwrap_or(request.version);
    Data::TaskApprove(event::TaskApprove {
        task: task_id(id),
        version,
    })
}

/// The `data` of a `task.scope` event. Paths and the reason are not logged.
pub(crate) fn task_scope(
    id: &str,
    request: &ScopeRequest,
    result: &Result<Task, TaskError>,
) -> Data {
    let version = result
        .as_ref()
        .ok()
        .map(|task| task.version)
        .unwrap_or(request.version);
    Data::TaskScope(event::TaskScope {
        task: task_id(id),
        version,
        add: request.add.len(),
        remove: request.remove.len(),
        reason_chars: request.reason.chars().count(),
    })
}

/// The `data` of a `task.transition` or `task.done` event. `before` is the
/// task as the route read it before the versioned move; without it a refusal
/// has no known origin.
pub(crate) fn task_transition(
    id: &str,
    before: Option<&Task>,
    request: &MoveRequest,
    result: &Result<Task, TaskError>,
) -> Data {
    let version = result
        .as_ref()
        .ok()
        .map(|task| task.version)
        .unwrap_or(request.version);
    let task = task_id(id);
    let from = before
        .map(|task| position(task.status, task.stage))
        .unwrap_or_default();
    if request.status == Status::Done {
        Data::TaskDone(event::TaskDone {
            task,
            version,
            from,
        })
    } else {
        Data::TaskTransition(event::TaskTransition {
            task,
            version,
            from,
            to: position(request.status, request.stage),
        })
    }
}

/// The `data` of a `task.comment` event.
pub(crate) fn task_comment(
    id: &str,
    request: &CommentRequest,
    result: &Result<TaskEvent, TaskError>,
) -> Data {
    Data::TaskComment(event::TaskComment {
        task: result
            .as_ref()
            .ok()
            .map(|event| task_id(&event.task))
            .unwrap_or_else(|| task_id(id)),
        comment: request.kind,
        body_chars: request.body.chars().count(),
    })
}

/// The `data` of a `task.link` event.
pub(crate) fn task_link(
    id: &str,
    request: &LinkRequest,
    result: &Result<Task, TaskError>,
) -> Data {
    let version = result
        .as_ref()
        .ok()
        .map(|task| task.version)
        .unwrap_or(request.version);
    Data::TaskLink(event::TaskLink {
        task: task_id(id),
        version,
        link: request.kind,
        other: task_id(&request.to),
        removed: request.remove,
    })
}

/// A task id for an event, when it has the shape of one.
fn task_id(id: &str) -> String {
    if valid_task_id(id) {
        id.to_string()
    } else {
        String::new()
    }
}

/// A mail id for an event, when `id` has the shape of one. Where an id
/// belongs a request may carry any text, and that text stays out.
fn mail_id(kind: char, id: &str) -> Option<String> {
    routes::valid_mail_id(kind, id).then(|| id.to_string())
}

/// An agent address for an event, when `address` is a bare name or a
/// qualified `name@slug`.
fn agent(address: &str) -> String {
    if routes::valid_address(address) {
        address.to_string()
    } else {
        String::new()
    }
}

/// A task event records the error the client got: the same status and code
/// the task routes answer with.
impl From<&TaskError> for Failure {
    fn from(error: &TaskError) -> Self {
        let (status, code) = match error {
            TaskError::NotFound(_) => (404, routes::code::NOT_FOUND),
            TaskError::Invalid(_) | TaskError::NotClosed(_) => {
                (422, routes::code::INVALID)
            }
            TaskError::Conflict { .. } => (409, routes::code::CONFLICT),
            TaskError::Unconfigured => (503, routes::code::STORE_UNCONFIGURED),
            TaskError::Store(_) => (502, routes::code::STORE),
        };
        Self { status, code }
    }
}

/// The project of a root header, when it names a trusted one.
fn project(root: &str) -> Option<event::Project> {
    let trusted = trust::load_trusted(&trust::trust_file()).ok()?;
    let project = trust::resolve(Some(root), &trusted).ok()?;
    Some(event::Project {
        id: project.id,
        name: project.name,
    })
}

/// What an operation's event says, before how it ended. Without its ids, an
/// operation that was refused for instance, it still says what was tried.
fn head(actor: &str, data: &Data) -> String {
    let (verb, made, to, in_thread, kind, chars) = match data {
        Data::MailCreateThread(d) => (
            "creates",
            if d.thread.is_empty() {
                "a thread".into()
            } else {
                format!("{} with {}", d.thread, d.message)
            },
            &d.to,
            String::new(),
            d.kind.as_str(),
            d.body_chars,
        ),
        Data::MailPost(d) => (
            "posts",
            if d.message.is_empty() {
                "a message".into()
            } else {
                d.message.clone()
            },
            &d.to,
            if d.thread.is_empty() {
                String::new()
            } else {
                format!(" in {}", d.thread)
            },
            d.kind.as_str(),
            d.body_chars,
        ),
        Data::MailMarkSeen(d) => {
            return if d.thread.is_empty() {
                format!("{actor} marks a thread seen up to {}", d.through)
            } else {
                format!("{actor} marks {} seen up to {}", d.thread, d.through)
            };
        }
        Data::MailListThreads(d) => {
            return format!(
                "{actor} lists {} thread{}",
                d.threads,
                if d.threads == 1 { "" } else { "s" }
            );
        }
        Data::MailReadThread(d) => {
            return if d.thread.is_empty() {
                format!("{actor} reads a thread ({} messages)", d.messages)
            } else {
                format!("{actor} reads {} ({} messages)", d.thread, d.messages)
            };
        }
        Data::MailClose(d) => {
            return if d.thread.is_empty() {
                format!("{actor} closes a thread")
            } else {
                format!("{actor} closes {}", d.thread)
            };
        }
        Data::TaskCreate(d) => {
            let made = if d.task.is_empty() {
                "a task".into()
            } else {
                d.task.clone()
            };
            return format!("{actor} creates {made} ({})", chars_of(d.title_chars));
        }
        Data::TaskSet(d) => {
            let made = if d.task.is_empty() {
                "a task".into()
            } else {
                d.task.clone()
            };
            return format!(
                "{actor} sets {made} to v{} ({})",
                d.version,
                d.fields.join(", ")
            );
        }
        Data::TaskApprove(d) => {
            let made = if d.task.is_empty() {
                "a task".into()
            } else {
                d.task.clone()
            };
            return format!("{actor} approves {made} to v{}", d.version);
        }
        Data::TaskScope(d) => {
            let made = if d.task.is_empty() {
                "a task".into()
            } else {
                d.task.clone()
            };
            return format!(
                "{actor} scopes {made} to v{} (+{} / -{} paths, {})",
                d.version,
                d.add,
                d.remove,
                chars_of(d.reason_chars)
            );
        }
        Data::TaskTransition(d) => {
            let made = if d.task.is_empty() {
                "a task".into()
            } else {
                d.task.clone()
            };
            return format!(
                "{actor} moves {made} from {} to {} (v{})",
                d.from, d.to, d.version
            );
        }
        Data::TaskDone(d) => {
            let made = if d.task.is_empty() {
                "a task".into()
            } else {
                d.task.clone()
            };
            let from = if d.from.is_empty() {
                "an unknown position"
            } else {
                &d.from
            };
            return format!(
                "{actor} completes {made} from {from} (v{})",
                d.version
            );
        }
        Data::TaskComment(d) => {
            let made = if d.task.is_empty() {
                "a task".into()
            } else {
                d.task.clone()
            };
            return format!(
                "{actor} comments on {made} ({}, {})",
                d.comment,
                chars_of(d.body_chars)
            );
        }
        Data::TaskLink(d) => {
            let made = if d.task.is_empty() {
                "a task".into()
            } else {
                d.task.clone()
            };
            let verb = if d.removed { "unlinks" } else { "links" };
            let other = if d.other.is_empty() {
                "a task".into()
            } else {
                d.other.clone()
            };
            return format!(
                "{actor} {verb} {made} {} {other} ({}, v{})",
                if d.removed { "from" } else { "to" },
                d.link,
                d.version
            );
        }
        // No other kind is written through here.
        data => return data.kind().as_str().to_string(),
    };
    let mut head = format!(
        "{actor} {verb} {made}{}{in_thread} ({kind}, {})",
        for_whom(to),
        chars_of(chars)
    );
    if let Data::MailPost(d) = data {
        if let Some(reply) = &d.reply_to {
            head.push_str(&format!(" answering {reply}"));
        }
        for added in &d.added {
            head.push_str(&format!("; adds {added}"));
        }
    }
    head
}

/// ` for <name>` when there is a recipient; nothing for all participants
/// or for a name that isn't one.
fn for_whom(to: &str) -> String {
    if to.is_empty() {
        String::new()
    } else {
        format!(" for {to}")
    }
}

/// `1 char`, `14 chars`.
fn chars_of(count: usize) -> String {
    if count == 1 {
        "1 char".into()
    } else {
        format!("{count} chars")
    }
}

/// A header's text, when it is UTF-8.
fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// Append to the log files, off the request path. A failed write is a
/// warning.
fn append(event: &Envelope) {
    let event = event.clone();
    tokio::task::spawn_blocking(move || {
        if let Err(error) = calllog::append(&event) {
            tracing::warn!(%error, "event not written");
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use specdev_api::event::Kind;
    use specdev_api::routes::MessageKind;

    use super::*;
    use crate::testkit::scenario;

    const REQUEST: &str = "rabcdef2345";

    fn project() -> Option<event::Project> {
        Some(event::Project {
            id: "0123456789abcdef".into(),
            name: "project".into(),
        })
    }

    /// A trace that keeps its events, and the list it keeps them in.
    fn captured(actor: &str) -> (Trace, Arc<std::sync::Mutex<Vec<Envelope>>>) {
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let trace = Trace::captured(actor, REQUEST, project(), events.clone());
        (trace, events)
    }

    /// The events a list holds.
    fn written(events: &Arc<std::sync::Mutex<Vec<Envelope>>>) -> Vec<Envelope> {
        events.lock().unwrap().clone()
    }

    /// `data` of an event, as JSON.
    fn data(event: &Envelope) -> serde_json::Value {
        serde_json::to_value(&event.data).unwrap()
    }

    /// A `data`, as JSON.
    fn shape(data: &Data) -> serde_json::Value {
        serde_json::to_value(data).unwrap()
    }

    fn new_thread(to: &str, subject: &str, body: &str) -> NewThread {
        NewThread {
            to: to.into(),
            subject: subject.into(),
            task: None,
            kind: MessageKind::Prompt,
            body: body.into(),
        }
    }

    fn post(thread: &str, to: &str, body: &str) -> Post {
        Post {
            thread: thread.into(),
            to: to.into(),
            kind: MessageKind::Report,
            body: body.into(),
            reply_to: None,
        }
    }

    fn test_thread(id: &str) -> specdev_api::routes::Thread {
        specdev_api::routes::Thread {
            id: id.into(),
            project: "project".into(),
            subject: "Unit 2".into(),
            task: None,
            participants: vec!["orch@project".into(), "coder@project".into()],
            status: specdev_api::routes::ThreadStatus::Open,
            created_by: "orch@project".into(),
            created: 1,
            updated: 2,
        }
    }

    fn message(id: &str, thread: &str, reply_to: Option<&str>) -> Message {
        Message {
            id: id.into(),
            project: "project".into(),
            thread: thread.into(),
            from: "orch".into(),
            to: "coder".into(),
            kind: MessageKind::Prompt,
            body: "x".into(),
            reply_to: reply_to.map(str::to_string),
            created: 1,
        }
    }

    fn task_new() -> specdev_api::task::NewTask {
        specdev_api::task::NewTask {
            title: "Private title".into(),
            slug: "private-task".into(),
            kind: specdev_api::task::Kind::Feature,
            priority: specdev_api::task::Priority::P2,
            risk: specdev_api::task::Risk::Safe,
            labels: Vec::new(),
            parent: None,
            source: None,
            scope: Vec::new(),
            body: String::new(),
            goal: String::new(),
            plan: String::new(),
            acceptance: String::new(),
        }
    }

    fn sample_task() -> Task {
        Task {
            id: "a234".into(),
            project: "project".into(),
            slug: Some("private-task".into()),
            title: "Private title".into(),
            kind: specdev_api::task::Kind::Feature,
            status: specdev_api::task::Status::InProgress,
            stage: Some(specdev_api::task::Stage::Implement),
            priority: specdev_api::task::Priority::P2,
            risk: specdev_api::task::Risk::Safe,
            grade: None,
            labels: Vec::new(),
            assignee: None,
            parent: None,
            source: None,
            scope: Vec::new(),
            body: String::new(),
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

    #[test]
    fn task_data_holds_ids_versions_field_names_and_lengths_only() {
        let task = sample_task();
        assert_eq!(
            shape(&task_created(&task_new(), &Ok(task.clone()))),
            json!({"task": "a234", "title_chars": 13})
        );
        assert_eq!(
            shape(&task_created(&task_new(), &Err(TaskError::Unconfigured))),
            json!({"task": "", "title_chars": 13})
        );

        let request = SetRequest {
            intent: None,
            version: 3,
            patch: specdev_api::task::TaskPatch {
                slug: None,
                title: Some("Private title".into()),
                labels: Some(vec!["api".into()]),
                kind: None,
                priority: None,
                risk: None,
                grade: None,
                assignee: None,
                parent: None,
                source: None,
                scope: None,
                body: None,
                goal: None,
                plan: None,
                acceptance: None,
                review: None,
                summary: None,
            },
        };
        assert_eq!(
            shape(&task_set("a234", &request, &Ok(task.clone()))),
            json!({"task": "a234", "version": 3, "fields": ["title", "labels"]})
        );
        assert_eq!(
            shape(&task_set(
                "not an id",
                &request,
                &Err(TaskError::Unconfigured)
            )),
            json!({"task": "", "version": 3, "fields": ["title", "labels"]})
        );

        let approve = ApproveRequest { version: 3 };
        let approved = task_approve("a234", &approve, &Ok(task.clone()));
        assert_eq!(approved.kind(), Kind::TaskApprove);
        assert_eq!(shape(&approved), json!({"task": "a234", "version": 3}));
        let scope = ScopeRequest {
            version: 3,
            add: vec!["private/path".into()],
            remove: Vec::new(),
            reason: "a private reason".into(),
        };
        let scoped = task_scope("a234", &scope, &Ok(task.clone()));
        assert_eq!(scoped.kind(), Kind::TaskScope);
        assert_eq!(
            shape(&scoped),
            json!({
                "task": "a234", "version": 3, "add": 1,
                "remove": 0, "reason_chars": 16
            })
        );

        let move_request = MoveRequest {
            version: 3,
            status: specdev_api::task::Status::InProgress,
            stage: Some(specdev_api::task::Stage::Verify),
            reason: None,
            max_attempts: None,
            baseline: None,
            max_in_progress: None,
            overlap_reason: None,
        };
        assert_eq!(
            shape(&task_transition(
                "a234",
                Some(&task),
                &move_request,
                &Ok(Task {
                    version: 4,
                    ..task.clone()
                })
            )),
            json!({
                "task": "a234", "version": 4,
                "from": "in-progress/implement", "to": "in-progress/verify"
            })
        );
        let done_request = MoveRequest {
            status: specdev_api::task::Status::Done,
            stage: None,
            ..move_request
        };
        let done = task_transition(
            "a234",
            Some(&task),
            &done_request,
            &Ok(Task {
                version: 4,
                ..task.clone()
            }),
        );
        assert_eq!(done.kind(), Kind::TaskDone);
        assert_eq!(
            shape(&done),
            json!({
                "task": "a234", "version": 4, "from": "in-progress/implement"
            })
        );
        let comment = CommentRequest {
            kind: specdev_api::task::EventKind::Report,
            body: "a private body".into(),
        };
        let event = TaskEvent {
            id: "event:1".into(),
            task: "a234".into(),
            at: 3,
            actor: "orch".into(),
            kind: comment.kind,
            body: comment.body.clone(),
            data: serde_json::Value::Null,
        };
        assert_eq!(
            shape(&task_comment("a234", &comment, &Ok(event))),
            json!({"task": "a234", "comment": "report", "body_chars": 14})
        );
        let link = LinkRequest {
            version: 3,
            to: "b234".into(),
            kind: specdev_api::task::LinkKind::Relates,
            remove: false,
        };
        assert_eq!(
            shape(&task_link("a234", &link, &Ok(task))),
            json!({
                "task": "a234", "version": 3, "link": "relates",
                "other": "b234", "removed": false
            })
        );
    }

    #[test]
    fn task_heads_and_failures_never_include_private_text() {
        let task = sample_task();
        let new = task_new();
        assert_eq!(
            head("orch", &task_created(&new, &Ok(task.clone()))),
            "orch creates a234 (13 chars)"
        );
        let request = SetRequest {
            intent: None,
            version: 3,
            patch: specdev_api::task::TaskPatch {
                slug: None,
                title: Some("Private title".into()),
                kind: None,
                priority: None,
                risk: None,
                grade: None,
                labels: None,
                assignee: None,
                parent: None,
                source: None,
                scope: None,
                body: None,
                goal: None,
                plan: None,
                acceptance: None,
                review: None,
                summary: None,
            },
        };
        assert_eq!(
            head("orch", &task_set("a234", &request, &Ok(task.clone()))),
            "orch sets a234 to v3 (title)"
        );
        let approve = ApproveRequest { version: 3 };
        assert_eq!(
            head("orch", &task_approve("a234", &approve, &Ok(task.clone()))),
            "orch approves a234 to v3"
        );
        let scope = ScopeRequest {
            version: 3,
            add: vec!["private/path".into()],
            remove: vec!["old/path".into()],
            reason: "a private reason".into(),
        };
        assert_eq!(
            head("orch", &task_scope("a234", &scope, &Ok(task.clone()))),
            "orch scopes a234 to v3 (+1 / -1 paths, 16 chars)"
        );
        let move_request = MoveRequest {
            version: 3,
            status: specdev_api::task::Status::InProgress,
            stage: Some(specdev_api::task::Stage::Verify),
            reason: None,
            max_attempts: None,
            baseline: None,
            max_in_progress: None,
            overlap_reason: None,
        };
        assert_eq!(
            head(
                "orch",
                &task_transition(
                    "a234",
                    Some(&task),
                    &move_request,
                    &Ok(task.clone())
                )
            ),
            "orch moves a234 from in-progress/implement to in-progress/verify (v3)"
        );
        let done_request = MoveRequest {
            status: specdev_api::task::Status::Done,
            stage: None,
            ..move_request
        };
        assert_eq!(
            head(
                "orch",
                &task_transition(
                    "a234",
                    Some(&task),
                    &done_request,
                    &Ok(task.clone())
                )
            ),
            "orch completes a234 from in-progress/implement (v3)"
        );
        let comment = CommentRequest {
            kind: specdev_api::task::EventKind::Report,
            body: "a private body".into(),
        };
        assert_eq!(
            head(
                "orch",
                &task_comment("a234", &comment, &Err(TaskError::Unconfigured))
            ),
            "orch comments on a234 (report, 14 chars)"
        );
        let link = LinkRequest {
            version: 3,
            to: "b234".into(),
            kind: specdev_api::task::LinkKind::Relates,
            remove: true,
        };
        assert_eq!(
            head("orch", &task_link("a234", &link, &Ok(task))),
            "orch unlinks a234 from b234 (relates, v3)"
        );

        for (error, status, code) in [
            (
                TaskError::NotFound("x".into()),
                404,
                routes::code::NOT_FOUND,
            ),
            (TaskError::Invalid("x".into()), 422, routes::code::INVALID),
            (
                TaskError::Conflict { current: 3 },
                409,
                routes::code::CONFLICT,
            ),
            (
                TaskError::Unconfigured,
                503,
                routes::code::STORE_UNCONFIGURED,
            ),
            (TaskError::Store("x".into()), 502, routes::code::STORE),
        ] {
            let failure = Failure::from(&error);
            assert_eq!((failure.status, failure.code), (status, code));
        }
    }

    #[test]
    fn a_task_operation_leaves_one_event_with_its_outcome() {
        scenario(async {
            let (trace, events) = captured("worker-1");
            let task = sample_task();
            trace
                .recorded(async { Ok::<_, TaskError>(task.clone()) }, |result| {
                    task_created(&task_new(), result)
                })
                .await
                .unwrap();
            trace
                .recorded(
                    async { Err::<Task, _>(TaskError::Conflict { current: 3 }) },
                    |result| {
                        task_set(
                            "a234",
                            &SetRequest {
                                intent: None,
                                version: 2,
                                patch: specdev_api::task::TaskPatch {
                                    slug: None,
                                    title: Some("Private title".into()),
                                    kind: None,
                                    priority: None,
                                    risk: None,
                                    grade: None,
                                    labels: None,
                                    assignee: None,
                                    parent: None,
                                    source: None,
                                    scope: None,
                                    body: None,
                                    goal: None,
                                    plan: None,
                                    acceptance: None,
                                    review: None,
                                    summary: None,
                                },
                            },
                            result,
                        )
                    },
                )
                .await
                .unwrap_err();
            let events = written(&events);
            assert_eq!(events.len(), 2);
            assert_eq!(events[0].kind, Kind::TaskCreate);
            assert_eq!(events[0].outcome, Outcome::Ok);
            assert_eq!(events[1].kind, Kind::TaskSet);
            assert_eq!(events[1].outcome, Outcome::Refused);
            assert_eq!(
                events[1].error_code.as_deref(),
                Some(routes::code::CONFLICT)
            );
            assert!(!events[0].summary.contains("Private title"));
            assert!(!events[1].summary.contains("Private title"));
        });
    }

    #[test]
    fn statuses_are_ok_refused_or_errors() {
        assert_eq!(outcome(200), Outcome::Ok);
        assert_eq!(outcome(304), Outcome::Ok);
        assert_eq!(outcome(404), Outcome::Refused);
        assert_eq!(outcome(422), Outcome::Refused);
        assert_eq!(outcome(502), Outcome::Error);
        assert_eq!(outcome(503), Outcome::Error);
    }

    #[test]
    fn a_trace_takes_the_request_s_shape_from_its_headers() {
        let mut headers = HeaderMap::new();
        headers.insert(ROOT_HEADER, "/nowhere/at/all".parse().unwrap());
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut trace = Trace::start(&headers);
        trace.sink = keeping(events.clone());
        trace.request(trace.mark(), "GET", "/status", 200, None, None);
        let event = written(&events).remove(0);
        // No request id sent and no agent named: a fresh id, the operator.
        assert!(event::valid_request_id(&event.request), "{}", event.request);
        assert_eq!(event.actor, "operator");
        // The session falls back to the root; an untrusted root is no project.
        assert_eq!(event.session, "/nowhere/at/all");
        assert!(event.project.is_none());
        assert_eq!(
            (event.source, event.v, event.kind),
            (Source::Server, event::VERSION, Kind::ServerRequest)
        );
        assert_eq!(event.id.len(), "0000000000000-xxxxxxxxxx".len());
        assert_eq!(event.at.len(), "2026-11-25T16:41:01.123Z".len());
        assert_eq!(event.summary, "GET /status");

        // The CLI's id is kept when it has the shape of one, else replaced.
        headers.insert(calllog::SESSION_HEADER, "s1".parse().unwrap());
        for (sent, kept) in [
            (REQUEST, true),
            ("", false),
            ("m4k7f3a2q9", false),
            ("rNot An Id", false),
        ] {
            headers.insert(calllog::REQUEST_HEADER, sent.parse().unwrap());
            let trace = Trace::start(&headers);
            assert_eq!(trace.request == sent, kept, "{sent:?}");
            assert_eq!(trace.session, "s1");
        }
        // An agent header that is no name is not the actor.
        for (sent, actor) in [("Coder", "operator"), ("coder-2", "coder-2")] {
            headers.insert(AGENT_HEADER, sent.parse().unwrap());
            assert_eq!(Trace::start(&headers).actor, actor);
        }
    }

    #[test]
    fn a_request_is_one_line_with_its_size_and_never_its_body() {
        let (trace, events) = captured("orch");
        trace.request(trace.mark(), "GET", "/mail/inbox", 200, None, None);
        trace.request(
            trace.mark(),
            "POST",
            "/mail/send",
            422,
            Some(41),
            Some("invalid_request"),
        );
        trace.request(trace.mark(), "GET", "/nope", 404, None, None);
        let events = written(&events);
        let lines: Vec<(Kind, String)> = events
            .iter()
            .map(|event| (event.kind, event.summary.clone()))
            .collect();
        assert_eq!(
            lines,
            [
                (Kind::ServerRequest, "GET /mail/inbox".into()),
                (
                    Kind::ServerRequest,
                    "POST /mail/send → 422 invalid_request".into()
                ),
                (Kind::ServerRequest, "GET /nope → 404".into()),
            ]
        );
        assert_eq!(
            data(&events[0]),
            json!({"method": "GET", "path": "/mail/inbox", "status": 200})
        );
        assert_eq!(data(&events[1])["body_bytes"], 41);
        assert_eq!(
            (events[0].outcome, events[0].error_code.clone()),
            (Outcome::Ok, None)
        );
        assert_eq!(
            (events[1].outcome, events[1].error_code.as_deref()),
            (Outcome::Refused, Some("invalid_request"))
        );
        // A failure whose body named no code still says it failed.
        assert_eq!(
            (events[2].outcome, events[2].error_code.as_deref()),
            (Outcome::Refused, None)
        );
        for event in &events {
            assert_eq!(event.request, REQUEST);
            assert_eq!(event.session, "orch");
            assert_eq!(event.project, project());
        }
    }

    #[test]
    fn mail_data_holds_ids_and_lengths_and_drops_what_is_neither() {
        let new = new_thread("coder", "Unit 2", "a private body");
        let first = message("mabc45", "tabcde", None);
        assert_eq!(
            shape(&created(&new, &Ok(first))),
            json!({
                "thread": "tabcde", "message": "mabc45", "kind": "prompt",
                "body_chars": 14, "to": "coder", "subject_chars": 6,
            })
        );
        let qualified = new_thread("orch@other", "Unit 2", "a private body");
        assert_eq!(
            serde_json::to_value(created(
                &qualified,
                &Ok(message("mabc45", "tabcde", None))
            ))
            .unwrap()["to"],
            "orch@other"
        );

        // Refused before anything was made: no ids, and the lengths still.
        let refused = || MailError::Invalid("the subject is empty".into());
        assert_eq!(
            shape(&created(&new, &Err(refused()))),
            json!({
                "thread": "", "message": "", "kind": "prompt",
                "body_chars": 14, "to": "coder", "subject_chars": 6,
            })
        );

        let reply = post("tabcde", "tester", "which tests?");
        let sent = Posted {
            message: message("mxyz23", "tabcde", Some("mabc45")),
            added: Some("tester".into()),
        };
        assert_eq!(
            shape(&posted(&reply, &Ok(sent))),
            json!({
                "thread": "tabcde", "message": "mxyz23", "kind": "report",
                "body_chars": 12, "to": "tester", "reply_to": "mabc45", "added": ["tester"],
            })
        );
        // Text that is no id or name is not logged, wherever it was put.
        let mut stray = post("any text at all", "Not A Name", "x");
        stray.reply_to = Some("neither is this".into());
        assert_eq!(
            shape(&posted(&stray, &Err(refused()))),
            json!({
                "thread": "", "message": "", "kind": "report",
                "body_chars": 1, "to": "", "added": [],
            })
        );
        // A reply the request named is kept when the post was refused.
        let mut answer = post("tabcde", "", "fine");
        answer.reply_to = Some("mabc45".into());
        assert_eq!(
            shape(&posted(&answer, &Err(refused())))["reply_to"],
            "mabc45"
        );

        assert_eq!(
            shape(&seen("tabcde", 7)),
            json!({"thread": "tabcde", "through": 7})
        );
        assert_eq!(shape(&seen("nope", 7)), json!({"thread": "", "through": 7}));
        let list = ThreadList {
            threads: Vec::new(),
        };
        assert_eq!(shape(&listed(&Ok(list.clone()))), json!({"threads": 0}));
        assert_eq!(shape(&listed(&Err(refused()))), json!({"threads": 0}));
        let detail = ThreadDetail {
            thread: test_thread("tabcde"),
            messages: vec![message("mabc45", "tabcde", None)],
        };
        assert_eq!(
            shape(&read("tabcde", &Ok(detail))),
            json!({"thread": "tabcde", "messages": 1})
        );
        assert_eq!(
            shape(&read("nope", &Err(refused()))),
            json!({"thread": "", "messages": 0})
        );
        assert_eq!(shape(&closed("tabcde")), json!({"thread": "tabcde"}));
        assert_eq!(shape(&closed("nope")), json!({"thread": ""}));
    }

    #[test]
    fn an_operation_leaves_one_event_with_how_it_ended() {
        scenario(async {
            let (trace, events) = captured("coder");
            let reply = post("tabcde", "tester", "done");
            let sent = Posted {
                message: message("mxyz23", "tabcde", None),
                added: Some("tester".into()),
            };
            let back = trace
                .recorded(async { Ok::<_, MailError>(sent) }, |result| {
                    posted(&reply, result)
                })
                .await
                .unwrap();
            assert_eq!(back.added.as_deref(), Some("tester"));

            trace
                .recorded(
                    async {
                        Err::<(), _>(MailError::Forbidden(
                            "only orch closes threads".into(),
                        ))
                    },
                    |_| closed("tabcde"),
                )
                .await
                .unwrap_err();
            // Without a store the event says so.
            trace
                .recorded(async { Err::<(), _>(MailError::Unconfigured) }, |_| {
                    seen("tabcde", 9)
                })
                .await
                .unwrap_err();
            // A silent trace writes nothing, and builds no event to write.
            Trace::silent()
                .recorded(async { Err::<(), _>(MailError::Unconfigured) }, |_| {
                    panic!("a silent trace builds no event")
                })
                .await
                .unwrap_err();

            let events = written(&events);
            let lines: Vec<(Kind, String)> = events
                .iter()
                .map(|event| (event.kind, event.summary.clone()))
                .collect();
            assert_eq!(
            lines,
            [
                (
                    Kind::MailPost,
                    "coder posts mxyz23 for tester in tabcde (report, 4 chars); adds tester"
                        .into()
                ),
                (Kind::MailClose, "coder closes tabcde → forbidden".into()),
                (
                    Kind::MailMarkSeen,
                    "coder marks tabcde seen up to 9 → store_unconfigured".into()
                ),
            ]
        );
            for event in &events {
                assert_eq!(
                    (event.actor.as_str(), event.request.as_str(), event.source),
                    ("coder", REQUEST, Source::Server)
                );
                assert_eq!(event.project, project());
                assert_eq!(event.session, "coder");
            }
            assert_eq!(
                (events[0].outcome, events[0].error_code.clone()),
                (Outcome::Ok, None)
            );
            assert_eq!(
                (events[1].outcome, events[1].error_code.as_deref()),
                (Outcome::Refused, Some("forbidden"))
            );
            assert_eq!(
                (events[2].outcome, events[2].error_code.as_deref()),
                (Outcome::Error, Some("store_unconfigured"))
            );
        });
    }

    #[test]
    fn heads_say_what_was_tried_without_its_ids() {
        let new = new_thread("coder", "", "x");
        assert_eq!(
            head("orch", &created(&new, &Err(MailError::Unconfigured))),
            "orch creates a thread for coder (prompt, 1 char)"
        );
        let sent = |id: &str| Posted {
            message: message(id, "tabcde", None),
            added: None,
        };
        assert_eq!(
            head(
                "coder",
                &posted(&post("tabcde", "", "x"), &Ok(sent("mxyz23")))
            ),
            "coder posts mxyz23 in tabcde (report, 1 char)"
        );
        assert_eq!(
            head(
                "coder",
                &posted(
                    &post("nope", "Coder", "xy"),
                    &Err(MailError::Unconfigured)
                )
            ),
            "coder posts a message (report, 2 chars)"
        );
        assert_eq!(
            head("coder", &seen("nope", 1)),
            "coder marks a thread seen up to 1"
        );
        assert_eq!(head("coder", &closed("nope")), "coder closes a thread");
        assert_eq!(
            head(
                "tui",
                &listed(&Ok(ThreadList {
                    threads: Vec::new(),
                }))
            ),
            "tui lists 0 threads"
        );
        assert_eq!(
            head(
                "tui",
                &read("nope", &Err::<ThreadDetail, _>(MailError::Unconfigured))
            ),
            "tui reads a thread (0 messages)"
        );
        // A kind that is no mail event is named.
        let other = Data::ServerRequest(event::ServerRequest {
            method: "GET".into(),
            path: "/status".into(),
            status: 200,
            body_bytes: None,
        });
        assert_eq!(head("orch", &other), "server.request");
    }
}

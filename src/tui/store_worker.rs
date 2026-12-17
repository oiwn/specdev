//! The stored-task engine: one serialized worker thread owns the remote
//! client and snapshot cache, while the TUI only sends requests and polls
//! results. No network or cache write runs on the UI thread.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use serde::de::DeserializeOwned;
use specdev_api::routes::{self, ThreadDetail, ThreadSummary};
use specdev_api::task::{RemarkAction, SetIntent, Task, TaskEvents};

use crate::config::Config;
use crate::md::{self, DocKind};
use crate::service::Client;
use crate::task::cache::{
    Cache, StoreClient, approve_stored, delete_stored, fetch_stored, remark_stored,
    tick_stored,
};

/// Read-only mail requests carry the TUI's caller name in `specdev-agent`;
/// the worker's other requests use the plain client.
pub(crate) trait MailClient {
    fn mail_get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String>;
}

impl MailClient for Client {
    fn mail_get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        let client = self.clone().with_agent(super::MAIL_AGENT.to_string());
        Client::get(&client, path).map_err(|error| error.to_string())
    }
}

/// The open task's last fetched history. A refresh with a matching version
/// reuses these events instead of fetching them again.
#[derive(Debug, Clone)]
pub(super) struct OpenRefresh {
    pub id: String,
    pub version: Option<u64>,
    pub events: TaskEvents,
}

#[derive(Debug, Clone)]
pub(super) enum Request {
    Refresh {
        open: Option<OpenRefresh>,
    },
    /// `index` is zero-based within the section, matching the stored view.
    Tick {
        id: String,
        version: u64,
        section: String,
        index: usize,
        undo: bool,
    },
    /// A `^^^` on the cursor target, placed like a Markdown file's remark:
    /// under the list item (indented), or after the block and its markers.
    /// `quote` is the target's text; a refetched body whose target no longer
    /// reads the same is refused.
    Remark {
        id: String,
        version: u64,
        block: usize,
        item: Option<usize>,
        quote: String,
        text: String,
    },
    ReplaceRemark {
        id: String,
        version: u64,
        block: usize,
        item: Option<usize>,
        quote: String,
        line: usize,
        original: String,
        text: String,
    },
    DeleteRemark {
        id: String,
        version: u64,
        block: usize,
        item: Option<usize>,
        quote: String,
        line: usize,
        original: String,
    },
    /// The operator approved the draft they read at `version`.
    Approve {
        id: String,
        version: u64,
    },
    DeleteTask {
        id: String,
        version: u64,
    },
    /// Poll the read-only mail routes: every thread of the project.
    MailList,
    /// Load one thread's messages. `watch` marks a fetch triggered by a
    /// thread whose message count grew; `from_count` is the count before the
    /// growth, so only messages after it are new for the notice.
    MailThread {
        id: String,
        watch: bool,
        from_count: usize,
    },
}

impl Request {
    pub(super) fn task_id(&self) -> Option<&str> {
        match self {
            Self::Refresh { .. } | Self::MailList | Self::MailThread { .. } => None,
            Self::Tick { id, .. }
            | Self::Remark { id, .. }
            | Self::ReplaceRemark { id, .. }
            | Self::DeleteRemark { id, .. }
            | Self::Approve { id, .. }
            | Self::DeleteTask { id, .. } => Some(id),
        }
    }

    pub(super) fn version(&self) -> u64 {
        match self {
            Self::Refresh { .. } | Self::MailList | Self::MailThread { .. } => 0,
            Self::Tick { version, .. }
            | Self::Remark { version, .. }
            | Self::ReplaceRemark { version, .. }
            | Self::DeleteRemark { version, .. }
            | Self::Approve { version, .. }
            | Self::DeleteTask { version, .. } => *version,
        }
    }

    fn set_version(&mut self, version: u64) {
        match self {
            Self::Refresh { .. }
            | Self::DeleteTask { .. }
            | Self::MailList
            | Self::MailThread { .. } => {}
            Self::Tick { version: at, .. }
            | Self::Remark { version: at, .. }
            | Self::ReplaceRemark { version: at, .. }
            | Self::DeleteRemark { version: at, .. }
            | Self::Approve { version: at, .. } => *at = version,
        }
    }

    fn is_write(&self) -> bool {
        self.task_id().is_some()
    }

    /// The same body transformation the worker will send, applied to the
    /// task currently shown so the UI can predict a write before it answers.
    pub(super) fn predict(&self, task: &Task) -> Result<Task, String> {
        let mut task = task.clone();
        match self {
            Self::Refresh { .. } | Self::MailList | Self::MailThread { .. } => {
                unreachable!("refresh is not a write")
            }
            Self::Tick {
                section,
                index,
                undo,
                ..
            } => {
                task.body = predict_tick(
                    &task.body,
                    section,
                    index.saturating_add(1),
                    !undo,
                )?;
            }
            Self::Remark {
                block,
                item,
                quote,
                text,
                ..
            } => {
                let doc = checked_doc(&task.id, &task.body, *block, *item, quote)?;
                task.body = doc.insert_remark(*block, *item, text)?;
            }
            Self::ReplaceRemark {
                block,
                item,
                quote,
                line,
                original,
                text,
                ..
            } => {
                let doc = checked_doc(&task.id, &task.body, *block, *item, quote)?;
                task.body = doc.replace_remark(*line, original, text)?;
            }
            Self::DeleteRemark {
                block,
                item,
                quote,
                line,
                original,
                ..
            } => {
                let doc = checked_doc(&task.id, &task.body, *block, *item, quote)?;
                task.body = doc.remove_remark(*line, original)?;
            }
            // A pending deletion leaves the shown task unchanged.
            Self::DeleteTask { .. } => return Ok(task),
            Self::Approve { .. } => task.approved = true,
        }
        task.version = task.version.saturating_add(1);
        task.updated = task.updated.saturating_add(1);
        Ok(task)
    }
}

fn checked_doc(
    id: &str,
    body: &str,
    block: usize,
    item: Option<usize>,
    quote: &str,
) -> Result<crate::tui::doc::Doc, String> {
    let doc = crate::tui::stored::body_doc(id, body);
    if doc.blocks.get(block).is_none() || doc.target_quote(block, item) != quote {
        return Err(format!(
            "task {id} changed under the remark's target; reopen it and try again"
        ));
    }
    Ok(doc)
}

fn remark_intent(
    body: &str,
    doc: &crate::tui::doc::Doc,
    block: usize,
    item: Option<usize>,
    action: RemarkAction,
) -> SetIntent {
    let target = &doc.blocks[block].md;
    let item_line = match (&target.kind, item) {
        (DocKind::List { items }, Some(index)) => {
            items.get(index).map(|item| item.line)
        }
        _ => None,
    };
    let target_line = item_line.unwrap_or(*target.lines.start());
    let heading = md::outline(body)
        .headings
        .into_iter()
        .rfind(|heading| heading.line < target_line);
    let start = heading.as_ref().map_or(0, |heading| heading.line);
    let index = item_line.map(|line| {
        doc.blocks[..=block]
            .iter()
            .filter_map(|block| match &block.md.kind {
                DocKind::List { items } => Some(items),
                _ => None,
            })
            .flatten()
            .filter(|item| start < item.line && item.line <= line)
            .count()
    });
    SetIntent::Remark {
        action,
        section: heading.map_or_else(String::new, |heading| heading.text),
        index,
    }
}

/// `task::body::tick` is private to the task command module. Keep the TUI's
/// prediction byte-for-byte equivalent: locate through the shared outline and
/// replace only the checkbox marker on that source line.
fn predict_tick(
    body: &str,
    section: &str,
    index: usize,
    checked: bool,
) -> Result<String, String> {
    let missing = || format!("no checkbox {index} in `## {section}`");
    let outline = crate::md::outline(body);
    let range = outline.section(section).ok_or_else(missing)?;
    let checkbox = outline
        .checkboxes
        .iter()
        .filter(|checkbox| range.contains(&checkbox.line))
        .nth(index.saturating_sub(1))
        .ok_or_else(missing)?;
    let marker = if checked { "[x]" } else { "[ ]" };
    let mut changed = String::with_capacity(body.len());
    let mut found = false;
    for (offset, line) in body.split_inclusive('\n').enumerate() {
        if offset + 1 == checkbox.line {
            let start = ["[ ]", "[x]", "[X]"]
                .into_iter()
                .find_map(|candidate| line.find(candidate))
                .ok_or_else(missing)?;
            changed.push_str(&line[..start]);
            changed.push_str(marker);
            changed.push_str(&line[start + 3..]);
            found = true;
        } else {
            changed.push_str(line);
        }
    }
    if found { Ok(changed) } else { Err(missing()) }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StoredView {
    pub task: Task,
    pub events: TaskEvents,
}

pub(super) enum Response {
    Refreshed {
        snapshot: Cache,
        open: Option<StoredView>,
        error: Option<String>,
    },
    Written {
        id: u64,
        snapshot: Cache,
        open: StoredView,
        error: Option<String>,
        events_fetched: bool,
    },
    Deleted {
        id: u64,
        task_id: String,
        snapshot: Cache,
        error: Option<String>,
    },
    Failed {
        id: u64,
        message: String,
        snapshot: Cache,
        /// The authoritative task fetched after a stale-version refusal.
        reloaded: Option<StoredView>,
    },
    MailList {
        result: Result<Vec<ThreadSummary>, String>,
    },
    MailThread {
        id: String,
        watch: bool,
        from_count: usize,
        result: Result<ThreadDetail, String>,
    },
}

#[derive(Debug)]
struct Envelope {
    id: u64,
    request: Request,
}

#[derive(Debug)]
struct WriteChain {
    id: String,
    base_version: u64,
    latest_version: u64,
    /// Every write in this chain moved exactly one version. A larger jump
    /// means a foreign write was replayed through the conflict refetch and
    /// breaks rebasing.
    intact: bool,
}

impl WriteChain {
    fn sent_version(&self, id: &str, base_version: u64) -> u64 {
        if self.id == id && self.intact && self.base_version == base_version {
            self.latest_version
        } else {
            base_version
        }
    }
}

/// The app-owned handle. Requests are queued without waiting; the worker
/// serializes them so a periodic refresh cannot race a versioned write.
pub(super) struct StoreWorker {
    requests: Sender<Envelope>,
    results: Receiver<Response>,
    pending: usize,
    refreshing: bool,
    mail_listing: bool,
    mail_threads: usize,
    next_id: u64,
    failure: Option<String>,
}

impl StoreWorker {
    pub(super) fn spawn<C>(
        config: Config,
        cache: Cache,
        client: Result<C, String>,
    ) -> Self
    where
        C: StoreClient + MailClient + Send + 'static,
    {
        let (requests, incoming) = mpsc::channel();
        let (results, replies) = mpsc::channel();
        std::thread::Builder::new()
            .name("specdev-tui-store".into())
            .spawn(move || {
                let mut cache = cache;
                let mut chain: Option<WriteChain> = None;
                let mut queued = VecDeque::new();
                loop {
                    while let Ok(envelope) = incoming.try_recv() {
                        queued.push_back(envelope);
                    }
                    let Some(envelope) = queued.pop_front() else {
                        let Ok(envelope) = incoming.recv() else {
                            break;
                        };
                        queued.push_back(envelope);
                        continue;
                    };
                    let Envelope { id, mut request } = envelope;
                    let task_id = request.task_id().map(str::to_string);
                    let base_version = request.version();
                    if !matches!(request, Request::DeleteTask { .. })
                        && let Some(id) = task_id.as_deref()
                        && let Some(chain) = &chain
                    {
                        request.set_version(chain.sent_version(id, base_version));
                    }
                    let sent_version = request.version();
                    let response = match &client {
                        Ok(client) => {
                            handle(client, &config, &mut cache, id, request)
                        }
                        Err(message) => match request {
                            Request::Refresh { .. } => Response::Refreshed {
                                snapshot: cache.clone(),
                                open: None,
                                error: Some(message.clone()),
                            },
                            Request::MailList => Response::MailList {
                                result: Err(message.clone()),
                            },
                            Request::MailThread {
                                id: thread_id,
                                watch,
                                from_count,
                            } => Response::MailThread {
                                id: thread_id,
                                watch,
                                from_count,
                                result: Err(message.clone()),
                            },
                            _ => {
                                cache.mark_stale();
                                Response::Failed {
                                    id,
                                    message: message.clone(),
                                    snapshot: cache.clone(),
                                    reloaded: None,
                                }
                            }
                        },
                    };
                    if let Response::Written { open, .. } = &response {
                        let own_step = open.task.version == sent_version.saturating_add(1);
                        let continues = chain.as_ref().is_some_and(|chain| {
                            chain.id == open.task.id
                                && chain.intact
                                && (base_version == chain.base_version
                                    || base_version == chain.latest_version)
                        });
                        if continues {
                            let chain = chain.as_mut().expect("the chain just matched");
                            chain.latest_version = open.task.version;
                            chain.intact = own_step;
                        } else {
                            chain = Some(WriteChain {
                                id: open.task.id.clone(),
                                base_version,
                                latest_version: open.task.version,
                                intact: own_step,
                            });
                        }
                    }
                    if let Response::Deleted { task_id, .. } = &response
                        && chain.as_ref().is_some_and(|chain| chain.id == *task_id)
                    {
                        chain = None;
                    }
                    let failed_task = matches!(&response, Response::Failed { .. })
                        .then(|| task_id)
                        .flatten();
                    if results.send(response).is_err() {
                        break;
                    }
                    if let Some(task_id) = failed_task {
                        // Later edits were predicted on the refused write. Drop
                        // them rather than sending stale versions or applying
                        // them without the change the operator saw refused.
                        while let Ok(envelope) = incoming.try_recv() {
                            queued.push_back(envelope);
                        }
                        for envelope in std::mem::take(&mut queued) {
                            if envelope.request.task_id() == Some(task_id.as_str()) {
                                let response = Response::Failed {
                                    id: envelope.id,
                                    message: "cancelled after an earlier write was refused"
                                        .to_string(),
                                    snapshot: cache.clone(),
                                    reloaded: None,
                                };
                                if results.send(response).is_err() {
                                    return;
                                }
                            } else {
                                queued.push_back(envelope);
                            }
                        }
                    }
                }
            })
            .expect("the TUI stored-task thread starts");
        Self {
            requests,
            results: replies,
            pending: 0,
            refreshing: false,
            mail_listing: false,
            mail_threads: 0,
            next_id: 0,
            failure: None,
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.pending > 0
    }

    pub(super) fn pending_count(&self) -> usize {
        self.pending
    }

    pub(super) fn busy(&self) -> bool {
        self.pending()
            || self.refreshing
            || self.mail_listing
            || self.mail_threads > 0
    }

    pub(super) fn mail_listing(&self) -> bool {
        self.mail_listing
    }

    /// Queue a write without waiting for earlier writes. The returned id lets
    /// the UI match its prediction to this exact response.
    pub(super) fn send(&mut self, request: Request) -> Result<u64, String> {
        let write = request.is_write();
        let is_refresh = matches!(request, Request::Refresh { .. });
        let is_mail_list = matches!(request, Request::MailList);
        let is_mail_thread = matches!(request, Request::MailThread { .. });
        if is_refresh && self.refreshing {
            return Err("a stored-task refresh is already in flight".into());
        }
        if is_mail_list && self.mail_listing {
            return Err("a mail refresh is already in flight".into());
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.requests.send(Envelope { id, request }).map_err(|_| {
            self.failure = Some("stored-task worker stopped".to_string());
            "stored-task worker stopped".to_string()
        })?;
        if write {
            self.pending += 1;
        } else if is_refresh {
            self.refreshing = true;
        } else if is_mail_list {
            self.mail_listing = true;
        } else if is_mail_thread {
            self.mail_threads += 1;
        }
        Ok(id)
    }

    /// Take one completed result, or the worker's terminal failure once.
    pub(super) fn poll(&mut self) -> Option<Response> {
        match self.results.try_recv() {
            Ok(response) => {
                match &response {
                    Response::Refreshed { .. } => self.refreshing = false,
                    Response::MailList { .. } => self.mail_listing = false,
                    Response::MailThread { .. } => {
                        self.mail_threads = self.mail_threads.saturating_sub(1);
                    }
                    Response::Written { .. }
                    | Response::Deleted { .. }
                    | Response::Failed { .. } => {
                        self.pending = self.pending.saturating_sub(1);
                    }
                }
                Some(response)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.pending = 0;
                self.refreshing = false;
                self.mail_listing = false;
                self.mail_threads = 0;
                self.failure
                    .get_or_insert_with(|| "stored-task worker stopped".into());
                None
            }
        }
    }

    pub(super) fn take_failure(&mut self) -> Option<String> {
        self.failure.take()
    }
}

fn handle<C: StoreClient + MailClient + ?Sized>(
    client: &C,
    config: &Config,
    cache: &mut Cache,
    id: u64,
    request: Request,
) -> Response {
    let task_id = request.task_id().map(str::to_string);
    let result = match request {
        Request::Refresh { open } => return refresh(client, cache, open),
        Request::MailList => {
            return Response::MailList {
                result: client
                    .mail_get::<specdev_api::routes::ThreadList>(
                        routes::MAIL_THREADS,
                    )
                    .map(|list| list.threads),
            };
        }
        Request::MailThread {
            id: thread_id,
            watch,
            from_count,
        } => {
            let result = client.mail_get::<ThreadDetail>(
                &routes::mail_thread_detail(&thread_id),
            );
            return Response::MailThread {
                id: thread_id,
                watch,
                from_count,
                result,
            };
        }
        Request::DeleteTask { id: task_id, version } => {
            delete_stored(client, &task_id, version).map(|reply| {
                let error = cache.refresh_after_delete(client, &reply.id).err();
                Response::Deleted {
                    id,
                    task_id: reply.id,
                    snapshot: cache.clone(),
                    error,
                }
            })
        }
        request => write(client, config, request).map(|task| {
            let mut error = cache.put(task.clone()).err();
            let (events, events_fetched) = match client.events(&task.id) {
                Ok(events) => (events, true),
                Err(message) => {
                    cache.mark_stale();
                    error.get_or_insert_with(|| {
                        format!("task saved, but its history could not refresh: {message}")
                    });
                    (TaskEvents { events: Vec::new() }, false)
                }
            };
            Response::Written {
                id,
                snapshot: cache.clone(),
                open: StoredView { task, events },
                error,
                events_fetched,
            }
        }),
    };
    match result {
        Ok(response) => response,
        Err(message) => {
            if conflict_error(&message)
                && let Some(task_id) = task_id.as_deref()
            {
                return reload_after_conflict(client, cache, id, task_id, &message);
            }
            if transport_error(&message) {
                cache.mark_stale();
            }
            Response::Failed {
                id,
                message,
                snapshot: cache.clone(),
                reloaded: None,
            }
        }
    }
}

fn transport_error(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("server unavailable")
        || message.contains("server is not running")
        || message.contains("did not answer")
        || message.starts_with("talking to specdev-server")
        || message.contains("connection refused")
        || message.contains("broken pipe")
}

fn conflict_error(message: &str) -> bool {
    message.starts_with("task-conflict: ") || message.ends_with(" (conflict)")
}

fn reload_after_conflict<C: StoreClient + ?Sized>(
    client: &C,
    cache: &mut Cache,
    id: u64,
    task_id: &str,
    refusal: &str,
) -> Response {
    let task = match fetch_stored(client, task_id) {
        Ok(task) => task,
        Err(error) => {
            return Response::Failed {
                id,
                message: format!("{refusal}; reload failed: {error}"),
                snapshot: cache.clone(),
                reloaded: None,
            };
        }
    };
    let mut message = format!("{refusal}; reloaded from the store");
    if let Err(error) = cache.reload(task.clone()) {
        message.push_str(&format!("; cache refresh failed: {error}"));
    }
    let events = client
        .events(task_id)
        .unwrap_or_else(|_| TaskEvents { events: Vec::new() });
    Response::Failed {
        id,
        message,
        snapshot: cache.clone(),
        reloaded: Some(StoredView { task, events }),
    }
}

fn refresh<C: StoreClient + ?Sized>(
    client: &C,
    cache: &mut Cache,
    open: Option<OpenRefresh>,
) -> Response {
    let mut error = cache.refresh(client).err();
    if error.is_some() {
        cache.mark_stale();
    }
    let open = match open {
        Some(open) => match load_view(client, &open) {
            Ok(view) => Some(view),
            Err(message) => {
                cache.mark_stale();
                error.get_or_insert(message);
                None
            }
        },
        None => None,
    };
    Response::Refreshed {
        snapshot: cache.clone(),
        open,
        error,
    }
}

fn load_view<C: StoreClient + ?Sized>(
    client: &C,
    open: &OpenRefresh,
) -> Result<StoredView, String> {
    let task = fetch_stored(client, &open.id)?;
    let events = if open.version == Some(task.version) {
        open.events.clone()
    } else {
        client.events(&open.id)?
    };
    Ok(StoredView { task, events })
}

fn write<C: StoreClient + ?Sized>(
    client: &C,
    config: &Config,
    request: Request,
) -> Result<Task, String> {
    match request {
        Request::Tick {
            id,
            version,
            section,
            index,
            undo,
        } => tick_stored(
            client,
            &id,
            version,
            &section,
            index.saturating_add(1),
            !undo,
            config,
        ),
        Request::Remark {
            id,
            version,
            block,
            item,
            quote,
            text,
        } => remark_stored(client, &id, version, config, |body| {
            let doc = checked_doc(&id, body, block, item, &quote)?;
            let changed = doc.insert_remark(block, item, &text)?;
            Ok((
                changed,
                remark_intent(body, &doc, block, item, RemarkAction::Add),
            ))
        }),
        Request::ReplaceRemark {
            id,
            version,
            block,
            item,
            quote,
            line,
            original,
            text,
        } => remark_stored(client, &id, version, config, |body| {
            let doc = checked_doc(&id, body, block, item, &quote)?;
            let changed = doc.replace_remark(line, &original, &text)?;
            Ok((
                changed,
                remark_intent(body, &doc, block, item, RemarkAction::Reword),
            ))
        }),
        Request::DeleteRemark {
            id,
            version,
            block,
            item,
            quote,
            line,
            original,
        } => remark_stored(client, &id, version, config, |body| {
            let doc = checked_doc(&id, body, block, item, &quote)?;
            let changed = doc.remove_remark(line, &original)?;
            Ok((
                changed,
                remark_intent(body, &doc, block, item, RemarkAction::Delete),
            ))
        }),
        Request::Approve { id, version } => approve_stored(client, &id, version),
        Request::Refresh { .. }
        | Request::DeleteTask { .. }
        | Request::MailList
        | Request::MailThread { .. } => {
            unreachable!(
                "requests that do not return an updated task are handled separately"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use serde::Serialize;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};
    use specdev_api::task::{
        EventKind, Kind, ListQuery, Priority, Risk, SetRequest, Stage, Status,
        TaskEvent, TaskList, TaskView,
    };
    use tempfile::TempDir;

    use super::*;
    use crate::task::cache::TaskClient;

    #[derive(Clone)]
    struct FakeStore {
        state: Arc<Mutex<State>>,
        block: Arc<Block>,
    }

    struct State {
        task: Task,
        events: Vec<TaskEvent>,
        fail: bool,
        conflict_once: bool,
        foreign_before_second: bool,
        posts: Vec<(String, Value)>,
        gets: Vec<String>,
    }

    struct Block {
        entered: Mutex<Option<Sender<()>>>,
        release: Mutex<bool>,
        changed: Condvar,
    }

    impl FakeStore {
        fn new(task: Task) -> Self {
            Self {
                state: Arc::new(Mutex::new(State {
                    task,
                    events: Vec::new(),
                    fail: false,
                    conflict_once: false,
                    foreign_before_second: false,
                    posts: Vec::new(),
                    gets: Vec::new(),
                })),
                block: Arc::new(Block {
                    entered: Mutex::new(None),
                    release: Mutex::new(false),
                    changed: Condvar::new(),
                }),
            }
        }

        fn hold_next_get(&self) -> Receiver<()> {
            let (entered, wait) = mpsc::channel();
            *self.block.entered.lock().unwrap() = Some(entered);
            *self.block.release.lock().unwrap() = false;
            wait
        }

        fn release(&self) {
            *self.block.release.lock().unwrap() = true;
            self.block.changed.notify_all();
        }
    }

    impl MailClient for FakeStore {
        fn mail_get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
            StoreClient::get(self, path)
        }
    }

    impl TaskClient for FakeStore {
        fn tasks(&self, query: &ListQuery) -> Result<TaskList, String> {
            StoreClient::tasks(self, query)
        }
    }

    impl StoreClient for FakeStore {
        fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
            let mut entered = self.block.entered.lock().unwrap();
            if let Some(sender) = entered.take() {
                let _ = sender.send(());
                drop(entered);
                let mut release = self.block.release.lock().unwrap();
                while !*release {
                    release = self.block.changed.wait(release).unwrap();
                }
                drop(release);
                entered = self.block.entered.lock().unwrap();
            }
            drop(entered);
            let mut state = self.state.lock().unwrap();
            state.gets.push(path.to_string());
            if state.fail {
                return Err("server unavailable".into());
            }
            let reply = if path == specdev_api::routes::TASKS {
                json!({ "tasks": [state.task.clone()] })
            } else if path
                == specdev_api::routes::TASK.replace("{id}", &state.task.id)
            {
                json!(TaskView {
                    task: state.task.clone(),
                    links: Vec::new(),
                })
            } else if path
                == specdev_api::routes::TASK_EVENTS.replace("{id}", &state.task.id)
            {
                json!(TaskEvents {
                    events: state.events.clone(),
                })
            } else {
                return Err(format!("unexpected GET {path}"));
            };
            serde_json::from_value(reply).map_err(|error| error.to_string())
        }

        fn post<B: Serialize, T: DeserializeOwned>(
            &self,
            path: &str,
            body: &B,
        ) -> Result<T, String> {
            let body =
                serde_json::to_value(body).map_err(|error| error.to_string())?;
            let mut state = self.state.lock().unwrap();
            state.posts.push((path.to_string(), body.clone()));
            if state.fail {
                return Err("server unavailable".into());
            }
            let reply = if path
                == specdev_api::routes::TASK_SET.replace("{id}", &state.task.id)
            {
                let request: SetRequest = serde_json::from_value(body).unwrap();
                if state.foreign_before_second && request.version == 2 {
                    state.foreign_before_second = false;
                    state.task.version = 3;
                    state.task.updated = 20;
                    state.task.body.push_str("\nForeign edit.\n");
                    return Err(
                        "specdev-server: task version conflict: current version 3; reload it and retry (conflict)".into(),
                    );
                }
                if state.conflict_once {
                    state.conflict_once = false;
                    state.task.version = 2;
                    state.task.updated = 20;
                    state.task.body.push_str("\nConcurrent edit.\n");
                    return Err(
                        "specdev-server: task version conflict: current version 2; reload it and retry (conflict)".into(),
                    );
                }
                state.task.version = request.version + 1;
                state.task.updated += 1;
                if let Some(body) = request.patch.body {
                    state.task.body = body;
                }
                json!({ "task": state.task.clone() })
            } else {
                return Err(format!("unexpected POST {path}"));
            };
            serde_json::from_value(reply).map_err(|error| error.to_string())
        }
    }

    fn task() -> Task {
        Task {
            id: "k7f3".into(),
            project: "p".into(),
            slug: None,
            title: "Stored task".into(),
            kind: Kind::Feature,
            status: Status::InProgress,
            stage: Some(Stage::Implement),
            priority: Priority::P2,
            risk: Risk::Safe,
            grade: None,
            labels: Vec::new(),
            assignee: None,
            parent: None,
            source: None,
            scope: Vec::new(),
            body:
                "## Plan\n\n- [ ] one\n- [ ] two\n\n## Acceptance\n\n- [ ] works\n"
                    .into(),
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
            version: 1,
        }
    }

    fn worker(store: &FakeStore) -> (TempDir, StoreWorker) {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::load_from(
            crate::calllog::project(dir.path()),
            &dir.path().join("cache"),
        );
        let worker =
            StoreWorker::spawn(Config::default(), cache, Ok(store.clone()));
        (dir, worker)
    }

    fn wait(worker: &mut StoreWorker) -> Response {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(response) = worker.poll() {
                return response;
            }
            assert!(Instant::now() < deadline, "stored-task worker timed out");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn tick_round_trip_updates_the_task_and_snapshot() {
        let store = FakeStore::new(task());
        let (_dir, mut worker) = worker(&store);
        worker
            .send(Request::Tick {
                id: "k7f3".into(),
                version: 1,
                section: "Plan".into(),
                index: 0,
                undo: false,
            })
            .unwrap();
        assert!(worker.pending_count() > 0);
        let Response::Written { open, snapshot, .. } = wait(&mut worker) else {
            panic!("tick did not write");
        };
        assert_eq!(worker.pending_count(), 0);
        assert!(open.task.body.contains("- [x] one"));
        assert_eq!(open.task.version, 2);
        assert_eq!(snapshot.tasks, vec![open.task.clone()]);
        assert_eq!(
            store.state.lock().unwrap().posts[0].1["intent"],
            json!({"kind": "tick", "section": "Plan", "index": 1, "text": "one", "checked": true})
        );
    }

    #[test]
    fn a_conflict_is_refetched_and_reapplied_once() {
        let store = FakeStore::new(task());
        store.state.lock().unwrap().conflict_once = true;
        let (_dir, mut worker) = worker(&store);
        worker
            .send(Request::Tick {
                id: "k7f3".into(),
                version: 1,
                section: "Plan".into(),
                index: 0,
                undo: false,
            })
            .unwrap();
        let Response::Written { open, .. } = wait(&mut worker) else {
            panic!("conflicted tick did not retry");
        };
        assert!(open.task.body.contains("Concurrent edit."));
        assert!(open.task.body.contains("- [x] one"));
        assert_eq!(open.task.version, 3);
        let state = store.state.lock().unwrap();
        assert_eq!(state.gets.len(), 3, "initial read, refetch, then history");
        let versions: Vec<_> = state
            .posts
            .iter()
            .map(|(_, body)| body["version"].as_u64().unwrap())
            .collect();
        assert_eq!(versions, [1, 2]);
    }

    #[test]
    fn a_down_refresh_keeps_the_snapshot_and_never_waits_on_the_caller() {
        let store = FakeStore::new(task());
        let (dir, mut worker) = worker(&store);
        worker
            .send(Request::Refresh {
                open: Some(OpenRefresh {
                    id: "k7f3".into(),
                    version: None,
                    events: TaskEvents { events: Vec::new() },
                }),
            })
            .unwrap();
        let Response::Refreshed { snapshot, .. } = wait(&mut worker) else {
            panic!("refresh did not finish");
        };
        assert!(!snapshot.stale);
        assert_eq!(snapshot.tasks.len(), 1);

        let entered = store.hold_next_get();
        store.state.lock().unwrap().fail = true;
        let started = Instant::now();
        worker
            .send(Request::Refresh {
                open: Some(OpenRefresh {
                    id: "k7f3".into(),
                    version: None,
                    events: TaskEvents { events: Vec::new() },
                }),
            })
            .unwrap();
        entered.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(started.elapsed() < Duration::from_millis(500));
        assert!(worker.poll().is_none(), "poll must not wait for the worker");
        store.release();
        let Response::Refreshed {
            snapshot, error, ..
        } = wait(&mut worker)
        else {
            panic!("failed refresh did not finish");
        };
        assert!(snapshot.stale);
        assert_eq!(snapshot.tasks.len(), 1, "offline rows stay visible");
        assert_eq!(error.as_deref(), Some("server unavailable"));
        assert!(dir.path().join("cache").exists());
    }

    #[test]
    fn queued_writes_rebase_only_an_own_one_version_increment() {
        for count in [3_u64, 5] {
            let store = FakeStore::new(task());
            let (_dir, mut worker) = worker(&store);
            for _ in 0..count {
                worker
                    .send(Request::Tick {
                        id: "k7f3".into(),
                        version: 1,
                        section: "Plan".into(),
                        index: 0,
                        undo: false,
                    })
                    .unwrap();
            }
            assert_eq!(worker.pending_count(), count as usize);
            for expected in 2..=count + 1 {
                let Response::Written { open, .. } = wait(&mut worker) else {
                    panic!("queued tick {expected} did not write");
                };
                assert_eq!(open.task.version, expected);
                assert_eq!(worker.pending_count(), (count + 1 - expected) as usize);
            }
            let state = store.state.lock().unwrap();
            let versions: Vec<_> = state
                .posts
                .iter()
                .map(|(_, body)| body["version"].as_u64().unwrap())
                .collect();
            assert_eq!(versions, (1..=count).collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_foreign_conflict_breaks_the_queued_write_chain() {
        let store = FakeStore::new(task());
        store.state.lock().unwrap().foreign_before_second = true;
        let (_dir, mut worker) = worker(&store);
        for _ in 0..3 {
            worker
                .send(Request::Tick {
                    id: "k7f3".into(),
                    version: 1,
                    section: "Plan".into(),
                    index: 0,
                    undo: false,
                })
                .unwrap();
        }
        let Response::Written { open, .. } = wait(&mut worker) else {
            panic!("first queued tick did not write");
        };
        assert_eq!(open.task.version, 2);
        let Response::Written { open, .. } = wait(&mut worker) else {
            panic!("the conflicted tick did not retry");
        };
        assert_eq!(open.task.version, 4, "the foreign write added a version");
        assert!(open.task.body.contains("Foreign edit."));
        let Response::Failed { message, .. } = wait(&mut worker) else {
            panic!("the third tick must conflict after the chain breaks");
        };
        assert!(message.contains("stale version 1"), "{message}");
        let state = store.state.lock().unwrap();
        let versions: Vec<_> = state
            .posts
            .iter()
            .map(|(_, body)| body["version"].as_u64().unwrap())
            .collect();
        assert_eq!(versions, [1, 2, 3], "the stale third tick sends no post");
    }

    #[test]
    fn a_refused_write_cancels_later_edits_of_the_same_task() {
        let store = FakeStore::new(task());
        store.state.lock().unwrap().fail = true;
        let (_dir, mut worker) = worker(&store);
        for _ in 0..2 {
            worker
                .send(Request::Tick {
                    id: "k7f3".into(),
                    version: 1,
                    section: "Plan".into(),
                    index: 0,
                    undo: false,
                })
                .unwrap();
        }
        let Response::Failed { message, .. } = wait(&mut worker) else {
            panic!("the first write should fail");
        };
        assert_eq!(message, "server unavailable");
        let Response::Failed { message, .. } = wait(&mut worker) else {
            panic!("the dependent write should be cancelled");
        };
        assert!(message.contains("cancelled after"), "{message}");
        assert_eq!(worker.pending_count(), 0);
        assert_eq!(store.state.lock().unwrap().gets.len(), 1);
    }

    #[test]
    fn refresh_reuses_events_at_the_fetched_version() {
        let store = FakeStore::new(task());
        let (_dir, mut worker) = worker(&store);
        let events = TaskEvents {
            events: vec![TaskEvent {
                id: "known-event".into(),
                task: "k7f3".into(),
                at: 2,
                actor: "operator".into(),
                kind: EventKind::Comment,
                body: "already fetched".into(),
                data: Value::Null,
            }],
        };
        worker
            .send(Request::Refresh {
                open: Some(OpenRefresh {
                    id: "k7f3".into(),
                    version: Some(1),
                    events: events.clone(),
                }),
            })
            .unwrap();
        let Response::Refreshed { open, .. } = wait(&mut worker) else {
            panic!("refresh did not finish");
        };
        assert_eq!(open.unwrap().events, events);
        let event_path = specdev_api::routes::TASK_EVENTS.replace("{id}", "k7f3");
        assert!(
            !store
                .state
                .lock()
                .unwrap()
                .gets
                .iter()
                .any(|path| path == &event_path),
            "unchanged task versions must not refetch events"
        );

        worker
            .send(Request::Refresh {
                open: Some(OpenRefresh {
                    id: "k7f3".into(),
                    version: None,
                    events: TaskEvents { events: Vec::new() },
                }),
            })
            .unwrap();
        let Response::Refreshed { .. } = wait(&mut worker) else {
            panic!("event refresh did not finish");
        };
        assert!(
            store
                .state
                .lock()
                .unwrap()
                .gets
                .iter()
                .any(|path| path == &event_path),
            "a task without a fetched version must load events"
        );
    }

    #[test]
    fn stored_remark_replace_and_delete_check_the_quote_and_original_line() {
        let mut task = task();
        task.body = task.body.replace("- [ ] one\n", "- [ ] one\n  ^^^ old\n");
        let store = FakeStore::new(task.clone());
        let (_dir, mut worker) = worker(&store);
        let doc = crate::tui::stored::body_doc("k7f3", &task.body);
        let quote = doc.target_quote(1, Some(0));
        worker
            .send(Request::ReplaceRemark {
                id: "k7f3".into(),
                version: 1,
                block: 1,
                item: Some(0),
                quote: quote.clone(),
                line: 4,
                original: "  ^^^ old".into(),
                text: "new".into(),
            })
            .unwrap();
        let Response::Written { open, .. } = wait(&mut worker) else {
            panic!("remark replace did not write");
        };
        assert!(open.task.body.contains("  ^^^ new\n"));
        assert_eq!(open.task.version, 2);

        worker
            .send(Request::DeleteRemark {
                id: "k7f3".into(),
                version: 2,
                block: 1,
                item: Some(0),
                quote,
                line: 4,
                original: "  ^^^ new".into(),
            })
            .unwrap();
        let Response::Written { open, .. } = wait(&mut worker) else {
            panic!("remark delete did not write");
        };
        assert!(!open.task.body.contains("^^^ new"));
        assert_eq!(open.task.version, 3);

        {
            let state = store.state.lock().unwrap();
            for ((_, request), action) in
                state.posts.iter().zip(["reword", "delete"])
            {
                assert_eq!(
                    request["intent"],
                    json!({"kind": "remark", "action": action, "section": "Plan", "index": 1})
                );
            }
        }
        let posts = store.state.lock().unwrap().posts.len();
        worker
            .send(Request::ReplaceRemark {
                id: "k7f3".into(),
                version: 3,
                block: 1,
                item: Some(0),
                quote: "changed target".into(),
                line: 4,
                original: "  ^^^ new".into(),
                text: "lost".into(),
            })
            .unwrap();
        assert!(!matches!(wait(&mut worker), Response::Written { .. }));
        assert_eq!(store.state.lock().unwrap().posts.len(), posts);
    }

    #[test]
    fn remark_requests_use_the_stored_body_and_check_the_quote() {
        let store = FakeStore::new(task());
        let (_dir, mut worker) = worker(&store);
        let quote = crate::tui::stored::body_doc("k7f3", &task().body)
            .target_quote(1, Some(0));
        worker
            .send(Request::Remark {
                id: "k7f3".into(),
                version: 1,
                block: 1,
                item: Some(0),
                quote,
                text: "why one?".into(),
            })
            .unwrap();
        let Response::Written {
            open,
            events_fetched,
            ..
        } = wait(&mut worker)
        else {
            panic!("remark did not write");
        };
        assert_eq!(
            open.task.body,
            task()
                .body
                .replace("- [ ] one\n", "- [ ] one\n  ^^^ why one?\n")
        );
        assert_eq!(
            store.state.lock().unwrap().posts[0].1["intent"],
            json!({"kind": "remark", "action": "add", "section": "Plan", "index": 1})
        );
        // The write's answer carries the task's fetched history.
        assert!(events_fetched);

        // A target whose text no longer matches (here: a stale quote) is
        // refused instead of landing on different content.
        worker
            .send(Request::Remark {
                id: "k7f3".into(),
                version: 2,
                block: 1,
                item: Some(1),
                quote: "something else".into(),
                text: "lost?".into(),
            })
            .unwrap();
        assert!(
            !matches!(wait(&mut worker), Response::Written { .. }),
            "a changed target must not be written"
        );
        assert_eq!(
            store.state.lock().unwrap().posts.len(),
            1,
            "only the first remark was posted"
        );
    }
}

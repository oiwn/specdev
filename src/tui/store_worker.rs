//! The stored-task engine: one serialized worker thread owns the remote
//! client and snapshot cache, while the TUI only sends requests and polls
//! results. No network or cache write runs on the UI thread.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use specdev_api::pipeline::Position;
use specdev_api::task::{EventKind, Task, TaskEvents};

use crate::config::Config;
use crate::task::cache::{
    Cache, StoreClient, advance_stored, comment_stored, fetch_stored,
    remark_stored, tick_stored,
};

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
    Advance {
        id: String,
        version: u64,
        to: Option<Position>,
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
    Comment {
        id: String,
        version: u64,
        kind: EventKind,
        text: String,
    },
}

impl Request {
    pub(super) fn task_id(&self) -> Option<&str> {
        match self {
            Self::Refresh { .. } => None,
            Self::Tick { id, .. }
            | Self::Advance { id, .. }
            | Self::Remark { id, .. }
            | Self::ReplaceRemark { id, .. }
            | Self::DeleteRemark { id, .. }
            | Self::Comment { id, .. } => Some(id),
        }
    }

    pub(super) fn version(&self) -> u64 {
        match self {
            Self::Refresh { .. } => 0,
            Self::Tick { version, .. }
            | Self::Advance { version, .. }
            | Self::Remark { version, .. }
            | Self::ReplaceRemark { version, .. }
            | Self::DeleteRemark { version, .. }
            | Self::Comment { version, .. } => *version,
        }
    }

    fn set_version(&mut self, version: u64) {
        match self {
            Self::Refresh { .. } => {}
            Self::Tick { version: at, .. }
            | Self::Advance { version: at, .. }
            | Self::Remark { version: at, .. }
            | Self::ReplaceRemark { version: at, .. }
            | Self::DeleteRemark { version: at, .. }
            | Self::Comment { version: at, .. } => *at = version,
        }
    }

    /// The same body transformation the worker will send, applied to the
    /// task currently shown so the UI can predict a write before it answers.
    pub(super) fn predict(&self, task: &Task) -> Result<Task, String> {
        let mut task = task.clone();
        match self {
            Self::Refresh { .. } => unreachable!("refresh is not a write"),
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
            Self::Advance { to, .. } => {
                let from = specdev_api::pipeline::Position {
                    status: task.status,
                    stage: task.stage,
                };
                let next = (*to).or_else(|| specdev_api::pipeline::next(from));
                if let Some(to) = next
                    && specdev_api::pipeline::is_legal(from, to)
                {
                    task.status = to.status;
                    task.stage = to.stage;
                }
            }
            // Timeline comments do not advance the task version.
            Self::Comment { .. } => return Ok(task),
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
    Failed {
        id: u64,
        message: String,
        snapshot: Cache,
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
    /// Every versioned write in this chain moved exactly one version. A
    /// comment's zero-version move is neutral; a larger jump means a foreign
    /// write was replayed through the conflict refetch and breaks rebasing.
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
    next_id: u64,
    failure: Option<String>,
}

impl StoreWorker {
    pub(super) fn spawn<C>(
        root: PathBuf,
        config: Config,
        cache: Cache,
        client: Result<C, String>,
    ) -> Self
    where
        C: StoreClient + Send + 'static,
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
                    let sent_version = task_id.as_deref().map_or(base_version, |id| {
                        chain
                            .as_ref()
                            .map_or(base_version, |chain| chain.sent_version(id, base_version))
                    });
                    if sent_version != base_version {
                        request.set_version(sent_version);
                    }
                    let versioned = !matches!(request, Request::Comment { .. });
                    let response = match &client {
                        Ok(client) => {
                            handle(client, &root, &config, &mut cache, id, request)
                        }
                        Err(message) => match request {
                            Request::Refresh { .. } => Response::Refreshed {
                                snapshot: cache.clone(),
                                open: None,
                                error: Some(message.clone()),
                            },
                            _ => {
                                cache.mark_stale();
                                Response::Failed {
                                    id,
                                    message: message.clone(),
                                    snapshot: cache.clone(),
                                }
                            }
                        },
                    };
                    if let Response::Written { open, .. } = &response {
                        let own_step = open.task.version == sent_version.saturating_add(1)
                            || (!versioned && open.task.version == sent_version);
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
        self.pending() || self.refreshing
    }

    /// Queue a write without waiting for earlier writes. The returned id lets
    /// the UI match its prediction to this exact response.
    pub(super) fn send(&mut self, request: Request) -> Result<u64, String> {
        let write = !matches!(request, Request::Refresh { .. });
        if !write && self.refreshing {
            return Err("a stored-task refresh is already in flight".into());
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.requests.send(Envelope { id, request }).map_err(|_| {
            self.failure = Some("stored-task worker stopped".to_string());
            "stored-task worker stopped".to_string()
        })?;
        if write {
            self.pending += 1;
        } else {
            self.refreshing = true;
        }
        Ok(id)
    }

    /// Take one completed result, or the worker's terminal failure once.
    pub(super) fn poll(&mut self) -> Option<Response> {
        match self.results.try_recv() {
            Ok(response) => {
                match &response {
                    Response::Refreshed { .. } => self.refreshing = false,
                    Response::Written { .. } | Response::Failed { .. } => {
                        self.pending = self.pending.saturating_sub(1);
                    }
                }
                Some(response)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.pending = 0;
                self.refreshing = false;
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

fn handle<C: StoreClient + ?Sized>(
    client: &C,
    root: &Path,
    config: &Config,
    cache: &mut Cache,
    id: u64,
    request: Request,
) -> Response {
    match request {
        Request::Refresh { open } => refresh(client, cache, open),
        request => {
            let result = write(client, root, config, request);
            match result {
                Ok(task) => {
                    let task_id = task.id.clone();
                    let mut error = cache.put(task.clone()).err();
                    let (events, events_fetched) = match client.events(&task_id) {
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
                }
                Err(message) => {
                    if transport_error(&message) {
                        cache.mark_stale();
                    }
                    Response::Failed {
                        id,
                        message,
                        snapshot: cache.clone(),
                    }
                }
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
    root: &Path,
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
        Request::Advance { id, version, to } => {
            advance_stored(client, root, config, &id, version, to)
        }
        Request::Remark {
            id,
            version,
            block,
            item,
            quote,
            text,
        } => remark_stored(client, &id, version, config, |body| {
            let doc = checked_doc(&id, body, block, item, &quote)?;
            doc.insert_remark(block, item, &text)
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
            doc.replace_remark(line, &original, &text)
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
            doc.remove_remark(line, &original)
        }),
        Request::Comment {
            id,
            version,
            kind,
            text,
        } => comment_stored(client, &id, version, kind, &text),
        Request::Refresh { .. } => unreachable!("refresh is handled before writes"),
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
        CommentRequest, Kind, ListQuery, MoveRequest, Priority, Risk, SetRequest,
        Stage, Status, TaskEvent, TaskList, TaskView,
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
            } else if path
                == specdev_api::routes::TASK_MOVE.replace("{id}", &state.task.id)
            {
                let request: MoveRequest = serde_json::from_value(body).unwrap();
                let from = Position {
                    status: state.task.status,
                    stage: state.task.stage,
                };
                state.task.version = request.version + 1;
                state.task.updated += 1;
                state.task.status = request.status;
                state.task.stage = request.stage;
                json!({ "task": state.task.clone(), "from": from.to_string() })
            } else if path
                == specdev_api::routes::TASK_COMMENT.replace("{id}", &state.task.id)
            {
                let request: CommentRequest = serde_json::from_value(body).unwrap();
                state.task.updated += 1;
                let event = TaskEvent {
                    id: "event-1".into(),
                    task: state.task.id.clone(),
                    at: state.task.updated,
                    actor: "operator".into(),
                    kind: request.kind,
                    body: request.body,
                    data: Value::Null,
                };
                state.events.push(event.clone());
                json!(event)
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
            approval: None,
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
        let worker = StoreWorker::spawn(
            dir.path().to_path_buf(),
            Config::default(),
            cache,
            Ok(store.clone()),
        );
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
    }

    #[test]
    fn a_refused_gate_comes_back_as_a_message_without_a_move() {
        let store = FakeStore::new(task());
        let (_dir, mut worker) = worker(&store);
        worker
            .send(Request::Advance {
                id: "k7f3".into(),
                version: 1,
                to: None,
            })
            .unwrap();
        let Response::Failed {
            message, snapshot, ..
        } = wait(&mut worker)
        else {
            panic!("gate refusal did not fail");
        };
        assert!(snapshot.tasks.is_empty(), "a gate refusal sends no move");
        assert!(
            message.contains("2 of 2 `## Plan` items unticked"),
            "{message}"
        );
        assert!(store.state.lock().unwrap().posts.is_empty());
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
    fn remark_and_comment_requests_use_the_stored_body_and_history() {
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
        let Response::Written { open, .. } = wait(&mut worker) else {
            panic!("remark did not write");
        };
        assert_eq!(
            open.task.body,
            task()
                .body
                .replace("- [ ] one\n", "- [ ] one\n  ^^^ why one?\n")
        );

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

        worker
            .send(Request::Comment {
                id: "k7f3".into(),
                version: 2,
                kind: EventKind::Comment,
                text: "looks good".into(),
            })
            .unwrap();
        let Response::Written { open, .. } = wait(&mut worker) else {
            panic!("comment did not write");
        };
        assert_eq!(open.events.events.len(), 1);
        assert_eq!(open.events.events[0].body, "looks good");
    }
}

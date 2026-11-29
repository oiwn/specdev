//! The stored-task engine: one serialized worker thread owns the remote
//! client and snapshot cache, while the TUI only sends requests and polls
//! results. No network or cache write runs on the UI thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use specdev_api::pipeline::Position;
use specdev_api::task::{EventKind, Task, TaskEvents};

use crate::config::Config;
use crate::task::cache::{
    Cache, StoreClient, advance_stored, comment_stored, fetch_stored,
    remark_stored, tick_stored,
};

#[derive(Debug)]
pub(super) enum Request {
    Refresh {
        open: Option<String>,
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
    Comment {
        id: String,
        version: u64,
        kind: EventKind,
        text: String,
    },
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
        snapshot: Cache,
        open: StoredView,
        error: Option<String>,
    },
    Failed {
        message: String,
        snapshot: Cache,
    },
}

/// The app-owned handle. Requests are queued without waiting; the worker
/// serializes them so a periodic refresh cannot race a versioned write.
pub(super) struct StoreWorker {
    requests: Sender<Request>,
    results: Receiver<Response>,
    pending: bool,
    refreshing: bool,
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
                for request in incoming {
                    let response = match &client {
                        Ok(client) => {
                            handle(client, &root, &config, &mut cache, request)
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
                                    message: message.clone(),
                                    snapshot: cache.clone(),
                                }
                            }
                        },
                    };
                    if results.send(response).is_err() {
                        break;
                    }
                }
            })
            .expect("the TUI stored-task thread starts");
        Self {
            requests,
            results: replies,
            pending: false,
            refreshing: false,
            failure: None,
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.pending
    }

    pub(super) fn busy(&self) -> bool {
        self.pending || self.refreshing
    }

    pub(super) fn send(&mut self, request: Request) -> Result<(), String> {
        let write = !matches!(request, Request::Refresh { .. });
        if (write && self.pending) || (!write && self.refreshing) {
            return Err("a stored-task request is already in flight".into());
        }
        self.requests.send(request).map_err(|_| {
            self.failure = Some("stored-task worker stopped".to_string());
            "stored-task worker stopped".to_string()
        })?;
        if write {
            self.pending = true;
        } else {
            self.refreshing = true;
        }
        Ok(())
    }

    /// Take one completed result, or the worker's terminal failure once.
    pub(super) fn poll(&mut self) -> Option<Response> {
        match self.results.try_recv() {
            Ok(response) => {
                match &response {
                    Response::Refreshed { .. } => self.refreshing = false,
                    Response::Written { .. } | Response::Failed { .. } => {
                        self.pending = false;
                    }
                }
                Some(response)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.pending = false;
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
    request: Request,
) -> Response {
    match request {
        Request::Refresh { open } => refresh(client, cache, open),
        request => {
            let result = write(client, root, config, request);
            match result {
                Ok(task) => {
                    let id = task.id.clone();
                    let mut error = cache.put(task.clone()).err();
                    let events = match client.events(&id) {
                        Ok(events) => events,
                        Err(message) => {
                            cache.mark_stale();
                            error.get_or_insert_with(|| {
                                format!("task saved, but its history could not refresh: {message}")
                            });
                            TaskEvents { events: Vec::new() }
                        }
                    };
                    Response::Written {
                        snapshot: cache.clone(),
                        open: StoredView { task, events },
                        error,
                    }
                }
                Err(message) => {
                    if transport_error(&message) {
                        cache.mark_stale();
                    }
                    Response::Failed {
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
    open: Option<String>,
) -> Response {
    let mut error = cache.refresh(client).err();
    if error.is_some() {
        cache.mark_stale();
    }
    let open = match open {
        Some(id) => match load_view(client, &id) {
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
    id: &str,
) -> Result<StoredView, String> {
    Ok(StoredView {
        task: fetch_stored(client, id)?,
        events: client.events(id)?,
    })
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
            let doc = crate::tui::stored::body_doc(&id, body);
            if doc.blocks.get(block).is_none()
                || doc.target_quote(block, item) != quote
            {
                return Err(format!(
                    "task {id} changed under the remark's target; reopen it and try again"
                ));
            }
            doc.insert_remark(block, item, &text)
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
            let reply = if path == specdev_api::v1::TASKS {
                json!({ "tasks": [state.task.clone()] })
            } else if path == specdev_api::v1::TASK.replace("{id}", &state.task.id)
            {
                json!(TaskView {
                    task: state.task.clone(),
                    links: Vec::new(),
                })
            } else if path
                == specdev_api::v1::TASK_EVENTS.replace("{id}", &state.task.id)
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
                == specdev_api::v1::TASK_SET.replace("{id}", &state.task.id)
            {
                if state.conflict_once {
                    state.conflict_once = false;
                    state.task.version = 2;
                    state.task.updated = 20;
                    state.task.body.push_str("\nConcurrent edit.\n");
                    return Err(
                        "specdev-server: task version conflict: current version 2; reload it and retry (conflict)".into(),
                    );
                }
                let request: SetRequest = serde_json::from_value(body).unwrap();
                state.task.version = request.version + 1;
                state.task.updated += 1;
                if let Some(body) = request.patch.body {
                    state.task.body = body;
                }
                json!({ "task": state.task.clone() })
            } else if path
                == specdev_api::v1::TASK_MOVE.replace("{id}", &state.task.id)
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
                == specdev_api::v1::TASK_COMMENT.replace("{id}", &state.task.id)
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
        assert!(worker.pending());
        let Response::Written { open, snapshot, .. } = wait(&mut worker) else {
            panic!("tick did not write");
        };
        assert!(!worker.pending());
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
        let Response::Failed { message, snapshot } = wait(&mut worker) else {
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
                open: Some("k7f3".into()),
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
                open: Some("k7f3".into()),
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

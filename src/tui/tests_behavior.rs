//! Behavior tests for `specdev tui`: key sequences in, screen text and file
//! contents out. They drive the app only through `Harness`, so they survive
//! the tui-realm refactor (task 0048) unchanged; only `Harness` is rewired.

#[path = "site_frames.rs"]
mod site_frames;

use std::cell::Cell;
use std::fs;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use specdev_api::routes::{
    Message, MessageKind, Thread, ThreadDetail, ThreadList, ThreadStatus,
    ThreadSummary,
};
use specdev_api::task::{
    ApproveRequest, DeleteReply, DeleteRequest, EventKind, Kind, Priority, Risk,
    SetRequest, Stage, Status, Task, TaskEvent, TaskEvents, TaskList, TaskView,
};

use super::app::{MailClient, Model, to_event};
use super::browser::Browser;
use crate::task::cache::{Cache, StoreClient, TaskClient};

/// The notice bar's hints, one per focus: what the operator reads to know
/// where the cursor is.
const WORK_PREFIX: &str = "work · Tab: mail · ";
const FILES_HINT: &str = "work · Tab: mail · ↑↓ file · PgUp/PgDn page · → view · [ ] group · r/s · q quit · ? help";
const BLOCK_HINT: &str = "work · Tab: mail · ↑↓ block · PgUp/PgDn page · → list items · ← files · Enter/e thread · c comment · d delete remark · q quit";
const ITEM_HINT: &str = "work · Tab: mail · ↑↓ item · Enter/e thread · c comment item · d delete remark · ← or Esc leave list · q quit";
const TASK_BLOCK_HINT: &str = "work · Tab: mail · ↑↓ block · PgUp/PgDn page · → list items · ← files · space tick · Enter/e thread · c ^^^ · d delete · a approve · q quit";
const TASK_ITEM_HINT: &str = "work · Tab: mail · ↑↓ item · space tick · Enter/e thread · c ^^^ · d delete · a approve · ← or Esc leave list · q quit";

/// The terminal the tests draw on: wide enough for every hint behind a
/// notice, tall enough for a page of blocks and the whole composer.
const WIDTH: u16 = 240;
const HEIGHT: u16 = 30;

/// Rows visible in each pane: the screen minus the notice bar and the
/// pane's own borders. PageUp/PageDown move by this many rows.
const ROWS: usize = HEIGHT as usize - 3;

/// A spec with one block of each kind: a heading, a paragraph, a list whose
/// second item carries a remark, a code block, and a closing paragraph.
const MIX: &str = "# Current Task Context: x\n\npara one\n\n- [ ] one\n- [ ] two\n  ^^^ why two\n\n```rust\nlet a = 1;\n```\n\ntail\n";

/// The task-list call, in memory: task behavior tests never open a socket.
struct FakeClient {
    reply: Result<TaskList, String>,
    calls: Cell<usize>,
}

impl FakeClient {
    fn new(reply: Result<TaskList, String>) -> Self {
        Self {
            reply,
            calls: Cell::new(0),
        }
    }
}

impl TaskClient for FakeClient {
    fn tasks(
        &self,
        _query: &specdev_api::task::ListQuery,
    ) -> Result<TaskList, String> {
        self.calls.set(self.calls.get() + 1);
        self.reply.clone()
    }
}

/// A slow refusal makes the in-flight state observable without a live server.
struct DownClient;

impl TaskClient for DownClient {
    fn tasks(
        &self,
        _query: &specdev_api::task::ListQuery,
    ) -> Result<TaskList, String> {
        Err("server unavailable".into())
    }
}

impl MailClient for DownClient {
    fn mail_get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        StoreClient::get(self, path)
    }
}

impl StoreClient for DownClient {
    fn get<T: DeserializeOwned>(&self, _path: &str) -> Result<T, String> {
        thread::sleep(Duration::from_millis(50));
        Err("server unavailable".into())
    }

    fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        _path: &str,
        _body: &B,
    ) -> Result<T, String> {
        thread::sleep(Duration::from_millis(50));
        Err("server unavailable".into())
    }
}

#[derive(Clone)]
struct MemoryStore {
    state: Arc<Mutex<MemoryState>>,
}

struct MemoryState {
    task: Task,
    deleted: bool,
    events: Vec<TaskEvent>,
    posts: Vec<(String, Value)>,
    fail: bool,
    error: Option<String>,
    delay: Duration,
    mail_threads: Vec<ThreadSummary>,
    mail_details: Vec<ThreadDetail>,
}

impl MemoryStore {
    fn new(task: Task) -> Self {
        Self {
            state: Arc::new(Mutex::new(MemoryState {
                task,
                deleted: false,
                events: Vec::new(),
                posts: Vec::new(),
                fail: false,
                error: None,
                delay: Duration::ZERO,
                mail_threads: Vec::new(),
                mail_details: Vec::new(),
            })),
        }
    }

    fn set_mail(&self, threads: Vec<ThreadSummary>, details: Vec<ThreadDetail>) {
        let mut state = self.state.lock().unwrap();
        state.mail_threads = threads;
        state.mail_details = details;
    }

    fn add_mail_message(&self, thread: &ThreadDetail) -> ThreadSummary {
        let mut state = self.state.lock().unwrap();
        let summary = {
            let summary = state
                .mail_threads
                .iter_mut()
                .find(|summary| summary.id == thread.thread.id)
                .expect("the thread is listed");
            summary.count = thread.messages.len();
            summary.updated = thread.thread.updated;
            summary.clone()
        };
        match state
            .mail_details
            .iter_mut()
            .find(|detail| detail.thread.id == thread.thread.id)
        {
            Some(detail) => *detail = thread.clone(),
            None => state.mail_details.push(thread.clone()),
        }
        summary
    }

    fn set_delay(&self, delay: Duration) {
        self.state.lock().unwrap().delay = delay;
    }

    fn set_fail(&self, fail: bool) {
        self.state.lock().unwrap().fail = fail;
    }

    fn set_error(&self, error: Option<&str>) {
        self.state.lock().unwrap().error = error.map(str::to_string);
    }

    fn body(&self) -> String {
        self.state.lock().unwrap().task.body.clone()
    }

    fn replace(&self, task: Task) {
        self.state.lock().unwrap().task = task;
    }

    fn posts(&self) -> Vec<(String, Value)> {
        self.state.lock().unwrap().posts.clone()
    }
}

impl TaskClient for MemoryStore {
    fn tasks(
        &self,
        query: &specdev_api::task::ListQuery,
    ) -> Result<TaskList, String> {
        StoreClient::tasks(self, query)
    }
}

impl MailClient for MemoryStore {
    fn mail_get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        StoreClient::get(self, path)
    }
}

impl StoreClient for MemoryStore {
    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        let delay = self.state.lock().unwrap().delay;
        if !delay.is_zero() {
            thread::sleep(delay);
        }
        let state = self.state.lock().unwrap();
        if state.fail {
            return Err("server unavailable".into());
        }
        if let Some(error) = &state.error {
            return Err(error.clone());
        }
        let reply = if path.split('?').next() == Some(specdev_api::routes::TASKS) {
            let tasks: Vec<_> = (!state.deleted)
                .then_some(&state.task)
                .into_iter()
                .collect();
            json!({ "tasks": tasks })
        } else if path == specdev_api::routes::MAIL_THREADS {
            json!(ThreadList {
                threads: state.mail_threads.clone(),
            })
        } else if let Some(id) = path.strip_prefix("/mail/threads/") {
            match state
                .mail_details
                .iter()
                .find(|detail| detail.thread.id == id)
            {
                Some(detail) => json!(detail),
                None => return Err(format!("thread {id} not found")),
            }
        } else if state.deleted {
            return Err("task not found".into());
        } else if path == specdev_api::routes::TASK.replace("{id}", &state.task.id)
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
        let body = serde_json::to_value(body).map_err(|error| error.to_string())?;
        let delay = self.state.lock().unwrap().delay;
        if !delay.is_zero() {
            thread::sleep(delay);
        }
        let mut state = self.state.lock().unwrap();
        state.posts.push((path.to_string(), body.clone()));
        if state.fail {
            return Err("server unavailable".into());
        }
        if let Some(error) = &state.error {
            return Err(error.clone());
        }
        let reply = if path
            == specdev_api::routes::TASK_SET.replace("{id}", &state.task.id)
        {
            let request: SetRequest = serde_json::from_value(body).unwrap();
            if request.version != state.task.version {
                return Err(
                    "specdev-server: task version conflict (conflict)".into()
                );
            }
            state.task.version += 1;
            state.task.updated += 1;
            if let Some(body) = request.patch.body {
                state.task.body = body;
            }
            json!({ "task": state.task.clone() })
        } else if path
            == specdev_api::routes::TASK_APPROVE.replace("{id}", &state.task.id)
        {
            let request: ApproveRequest = serde_json::from_value(body).unwrap();
            if request.version != state.task.version {
                return Err(
                    "specdev-server: task version conflict (conflict)".into()
                );
            }
            state.task.version += 1;
            state.task.updated += 1;
            state.task.approved = true;
            json!({ "task": state.task.clone() })
        } else if path
            == specdev_api::routes::TASK_DELETE.replace("{id}", &state.task.id)
        {
            let request: DeleteRequest = serde_json::from_value(body).unwrap();
            if request.version != state.task.version {
                return Err(
                    "specdev-server: task version conflict (conflict)".into()
                );
            }
            assert!(matches!(state.task.status, Status::Done | Status::Dropped));
            state.deleted = true;
            state.events.clear();
            json!(DeleteReply {
                id: state.task.id.clone()
            })
        } else {
            return Err(format!("unexpected POST {path}"));
        };
        serde_json::from_value(reply).map_err(|error| error.to_string())
    }
}

/// A scratch project in a temp dir: `specs/` with `tracks/`, holding the
/// files a test hands in.
struct Project {
    dir: tempfile::TempDir,
}

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("specs/tracks")).unwrap();
        let project = Self { dir };
        for (path, content) in files {
            project.write(path, content);
        }
        project
    }

    fn write(&self, path: &str, content: &str) {
        fs::write(self.dir.path().join(path), content).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.dir.path().join(path)).unwrap()
    }
}

fn stored_task() -> Task {
    Task {
        id: "k7f3".into(),
        project: "specdev".into(),
        slug: None,
        title: "Show stored tasks".into(),
        kind: Kind::Feature,
        status: Status::InProgress,
        stage: Some(Stage::Implement),
        priority: Priority::P1,
        risk: Risk::NeedsApproval,
        grade: None,
        labels: vec!["api".into(), "task-store".into()],
        assignee: Some("worker-2".into()),
        parent: None,
        source: None,
        scope: vec!["src/tui".into()],
        body: "## Plan\n\n- [ ] one\n- [ ] two\n\n## Acceptance\n\n- [ ] works\n"
            .into(),
        goal: "List cached work.".into(),
        plan: "Render the task fields.".into(),
        acceptance: "The task opens read-only.".into(),
        review: "Pending operator review.".into(),
        summary: "Shipped in the TUI.".into(),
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

fn task_with(
    id: &str,
    slug: Option<&str>,
    status: Status,
    stage: Option<Stage>,
    updated: i64,
) -> Task {
    let mut task = stored_task();
    task.id = id.into();
    task.slug = slug.map(str::to_string);
    task.title = format!("Long title for {id}");
    task.status = status;
    task.stage = stage;
    task.updated = updated;
    task
}

/// Write a snapshot through the fake client, then load it as a stale cache, as
/// a restart of the TUI would.
fn cached_browser(project: &Project) -> Browser {
    browser_with_cached_task(project, stored_task())
}

fn browser_with_cached_task(project: &Project, task: Task) -> Browser {
    browser_with_cached_tasks(project, vec![task])
}

fn browser_with_cached_tasks(project: &Project, tasks: Vec<Task>) -> Browser {
    let dir = project.dir.path().join("cache");
    let api_project = crate::calllog::project(project.dir.path());
    let mut cache = Cache::load_from(api_project.clone(), &dir);
    cache
        .refresh(&FakeClient::new(Ok(TaskList { tasks })))
        .unwrap();
    Browser::with_cache(project.dir.path(), Cache::load_from(api_project, &dir))
}

fn online_browser(project: &Project, task: Task) -> Browser {
    let mut cache = Cache::load_from(
        crate::calllog::project(project.dir.path()),
        &project.dir.path().join("cache"),
    );
    cache.tasks = vec![task];
    cache.stale = false;
    Browser::with_cache(project.dir.path(), cache)
}

/// The only place that touches the model: starts it on a temp project, feeds
/// it keys the way the event loop does (a frame, then the key), and reads the
/// screen and the files back. Tests see panes, hints, notices, and file
/// contents, never `Model` fields.
///
/// The tui-realm refactor (task 0048) rewired this struct and nothing else:
/// `start`, `key`, `ctrl`, `draw`, `quit`, and the color `framed` compares
/// against.
struct Harness {
    project: Project,
    model: Model,
    terminal: Terminal<TestBackend>,
}

impl Harness {
    /// The app on `project`, as `specdev tui` starts: the first file
    /// previewed, the files pane focused.
    fn start(project: Project) -> Self {
        let model = Model::new(project.dir.path()).expect("a specs project");
        let terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
        Self {
            project,
            model,
            terminal,
        }
    }

    fn start_with_browser(project: Project, browser: Browser) -> Self {
        let model = Model::with_browser(project.dir.path(), browser)
            .expect("a specs project");
        let terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
        Self {
            project,
            model,
            terminal,
        }
    }

    fn start_with_store<C>(project: Project, browser: Browser, store: C) -> Self
    where
        C: StoreClient + MailClient + Send + 'static,
    {
        let model = Model::with_store(project.dir.path(), browser, store)
            .expect("a specs project");
        let terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
        Self {
            project,
            model,
            terminal,
        }
    }

    fn settle_store(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            self.model.tick();
            if !self.model.store_busy() {
                break;
            }
            assert!(Instant::now() < deadline, "stored-task worker timed out");
            thread::sleep(Duration::from_millis(5));
        }
        self.model.tick();
    }

    fn cached(project: Project) -> Self {
        let browser = cached_browser(&project);
        Self::start_with_browser(project, browser)
    }

    fn refresh_tasks(&mut self, client: &impl TaskClient) -> bool {
        self.model.refresh_tasks_with(client)
    }

    /// The app on a project holding one file, `specs/ctx.md`.
    fn on(content: &str) -> Self {
        Self::start(Project::new(&[("specs/ctx.md", content)]))
    }

    /// One key, as the event loop handles it: against the last frame, so
    /// paging reads the sizes the screen has now.
    fn key(&mut self, code: KeyCode) {
        self.draw();
        self.press(KeyEvent::new(code, KeyModifiers::NONE));
    }

    /// A character key: a one-key command, or a letter typed into a box.
    fn ch(&mut self, c: char) {
        self.key(KeyCode::Char(c));
    }

    /// Text typed into the composer.
    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.ch(c);
        }
    }

    /// Ctrl plus a letter.
    fn ctrl(&mut self, c: char) {
        self.draw();
        self.press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    }

    /// A key press, handed to whatever has the focus as the event loop does.
    fn press(&mut self, key: KeyEvent) {
        self.model
            .handle(&to_event(ratatui::crossterm::event::Event::Key(key)));
    }

    /// The file at `path`, as it is on disk.
    fn read(&self, path: &str) -> String {
        self.project.read(path)
    }

    /// Whether the last key made the app quit.
    fn quit(&self) -> bool {
        self.model.quit
    }

    fn draw(&mut self) -> Buffer {
        self.terminal.draw(|f| self.model.draw(f)).unwrap();
        self.terminal.backend().buffer().clone()
    }

    /// The rows of the screen, trailing blanks trimmed.
    fn rows(&mut self) -> Vec<String> {
        let buffer = self.draw();
        (0..buffer.area.height)
            .map(|y| row_text(&buffer, y, 0..buffer.area.width))
            .collect()
    }

    /// The whole screen, one row per line.
    fn screen(&mut self) -> String {
        self.rows().join("\n")
    }

    /// The notice bar (the last row): the focused pane's hint, with the
    /// notice in front of it when there is one.
    fn bar(&mut self) -> String {
        self.rows().pop().unwrap()
    }

    /// Whether a row carries exactly this text between its borders: a box's
    /// question, or its key line.
    fn has_line(&mut self, line: &str) -> bool {
        const BORDERS: [char; 4] = ['│', '┃', '╭', '╮'];
        self.rows().iter().any(|row| {
            row.split(BORDERS).any(|part| {
                let text = part.trim();
                text == line
                    // A view block's row may start with its gutter number.
                    || text.split_once(' ').is_some_and(|(number, rest)| {
                        !number.is_empty()
                            && number.chars().all(|c| c.is_ascii_digit())
                            && rest.trim() == line
                    })
            })
        })
    }

    /// The files row under the cursor, without its `▶` pointer.
    fn pointed(&mut self) -> String {
        self.after("▶ ")
    }

    /// Whether a box titled `title` is drawn over the panes: the composer,
    /// the help, or a confirmation.
    fn shows_box(&mut self, title: &str) -> bool {
        let screen = self.screen();
        screen.contains(&format!("┏ {title} "))
            || screen.contains(&format!("╭ {title} "))
    }

    /// Whether the comment composer is open, commenting or editing.
    fn composing(&mut self) -> bool {
        self.shows_box("comment")
            || self.shows_box("comment on item")
            || self.shows_box("edit remark")
    }

    /// The text in the composer's input (its first row, after the `›`).
    fn typed(&mut self) -> String {
        self.after("› ")
    }

    /// What follows `marker` on the first row that shows it, up to the
    /// border that ends its pane or box.
    fn after(&mut self, marker: &str) -> String {
        self.rows()
            .iter()
            .find_map(|row| row.split_once(marker))
            .map(|(_, rest)| {
                rest.split(['│', '┃'])
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_string()
            })
            .unwrap_or_default()
    }

    /// Foreground color of the first cell of `needle` on the drawn screen.
    fn fg_of(&mut self, needle: &str) -> Option<ratatui::style::Color> {
        let buffer = self.draw();
        (0..buffer.area.height).find_map(|y| {
            let row = row_text(&buffer, y, 0..buffer.area.width);
            let at = row.find(needle)?;
            let x = row[..at].chars().count() as u16;
            Some(buffer[(x, y)].fg)
        })
    }

    /// The text inside the view's cursor frame: the selected block, or in
    /// item mode the picked item with its remarks. Empty when nothing in
    /// the view is framed, i.e. the files pane has the focus.
    fn framed(&mut self) -> String {
        let buffer = self.draw();
        let accent = self.model.theme.selection.fg;
        let (width, height) = (buffer.area.width, buffer.area.height);
        // The cursor is the one thick frame in the selection color: panes
        // and the composer are thick in the dialog color, remark boxes are
        // rounded.
        let corner = |x: u16, y: u16| {
            let cell = &buffer[(x, y)];
            cell.symbol() == "┏" && Some(cell.fg) == accent
        };
        let Some(top) = (0..height).find(|&y| (0..width).any(|x| corner(x, y)))
        else {
            return String::new();
        };
        let left = (0..width).find(|x| corner(*x, top)).unwrap();
        let right = (left + 1..width)
            .find(|&x| buffer[(x, top)].symbol() == "┓")
            .unwrap_or(width - 1);
        let bottom = (top + 1..height)
            .find(|&y| buffer[(left, y)].symbol() == "┗")
            .unwrap_or(height - 1);
        (top + 1..bottom)
            .map(|y| row_text(&buffer, y, left + 1..right).trim().to_string())
            .filter(|row| !row.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Columns `columns` of row `y`, trailing blanks trimmed.
fn row_text(buffer: &Buffer, y: u16, columns: std::ops::Range<u16>) -> String {
    columns
        .map(|x| buffer[(x, y)].symbol())
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// One Markdown file per browser group: a track and a spec.
fn grouped() -> Project {
    Project::new(&[
        (
            "specs/tracks/alpha.md",
            "# Track: alpha\n\n## Goal\n\nShip it.\n\n## Checkpoints\n\n- 2026-11-20 — opened\n",
        ),
        ("specs/ctx.md", MIX),
    ])
}

/// A hint without the screen label in front of it.
fn hint(text: &str) -> &str {
    text.strip_prefix(WORK_PREFIX).unwrap_or(text)
}

/// What the notice bar shows: the screen label, the notice, then the hint.
fn bar(notice: &str, hint: &str) -> String {
    format!("{WORK_PREFIX}{notice}  — {}", self::hint(hint))
}

#[test]
fn opens_on_the_first_file_with_it_previewed_and_the_files_focused() {
    let mut h = Harness::start(Project::new(&[
        ("specs/ctx.md", "# Current Task Context: x\n\na paragraph\n"),
        ("specs/overview.md", "Overview text\n"),
    ]));
    // No tracks: the first spec, in file order.
    assert_eq!(h.pointed(), "ctx");
    let screen = h.screen();
    assert!(screen.contains("── specs"), "{screen}");
    assert!(screen.contains("/specs/ctx.md"), "the open file's title");
    assert!(
        screen.contains("a paragraph"),
        "previewed without a keypress"
    );
    // The files pane has the focus: a thick frame, and its hint in the bar.
    assert!(screen.starts_with("┏ files"), "{screen}");
    assert_eq!(h.bar(), FILES_HINT);
}

#[test]
fn moving_the_files_cursor_previews_the_file_at_once() {
    let mut h = Harness::start(Project::new(&[
        ("specs/ctx.md", "# Current Task Context: x\n\na paragraph\n"),
        ("specs/overview.md", "Overview text\n"),
        ("specs/ideas.md", "Ideas text\n"),
    ]));
    // Files sit in name order: ctx, ideas, overview.
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "ideas");
    let screen = h.screen();
    assert!(
        screen.contains("/specs/ideas.md") && screen.contains("Ideas text"),
        "{screen}"
    );
    assert!(
        !screen.contains("a paragraph"),
        "the last file is gone: {screen}"
    );
    // `k` and `j` move too, and the list stops at both ends.
    h.ch('k');
    assert_eq!(h.pointed(), "ctx");
    h.key(KeyCode::Up);
    assert_eq!(h.pointed(), "ctx");
    h.ch('j');
    h.ch('j');
    assert_eq!(h.pointed(), "overview");
    assert!(h.screen().contains("Overview text"));
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "overview");
}

#[test]
fn files_are_grouped_as_tracks_then_specs() {
    let mut h = Harness::start(grouped());
    let screen = h.screen();
    for text in ["── tracks", "alpha", "── specs", "ctx"] {
        assert!(screen.contains(text), "`{text}` missing: {screen}");
    }
    assert_eq!(h.pointed(), "alpha");
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "ctx");
}

#[test]
fn nested_specs_fold_under_folder_rows_and_reload_when_a_file_is_added() {
    let project = Project::new(&[("specs/ctx.md", "# Context\n")]);
    fs::create_dir_all(project.dir.path().join("specs/research")).unwrap();
    fs::create_dir_all(project.dir.path().join("specs/other")).unwrap();
    project.write("specs/research/latency.md", "# Latency\n");
    project.write("specs/other/latency.md", "# Other latency\n");
    let mut h = Harness::start(project);

    // Top-level files first, then a folded row per folder, by name, with its
    // count; the files inside go by their own name.
    let screen = h.screen();
    for text in ["── specs", "ctx", "▸ other  1", "▸ research  1"] {
        assert!(screen.contains(text), "`{text}` missing: {screen}");
    }
    assert!(!screen.contains("latency"), "folded away: {screen}");
    assert_eq!(h.pointed(), "ctx");
    // The cursor stops on the folder rows; the view keeps the file it has.
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "▸ other  1");
    assert!(
        h.screen().contains("/specs/ctx.md"),
        "no preview from a fold row"
    );
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "▸ research  1");
    h.key(KeyCode::Enter);
    assert_eq!(h.pointed(), "▾ research");
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "latency");
    assert!(h.screen().contains("/specs/research/latency.md"));
    // `←` goes up to the folder's row, then closes it; the view keeps the file.
    h.key(KeyCode::Left);
    assert_eq!(h.pointed(), "▾ research");
    h.key(KeyCode::Left);
    assert_eq!(h.pointed(), "▸ research  1");
    assert!(h.screen().contains("/specs/research/latency.md"));
    h.key(KeyCode::Enter);
    assert!(!h.model.browser.stale());

    // A file an agent adds is listed on the next look: the folder stays open
    // and the cursor keeps its row.
    h.project
        .write("specs/research/throughput.md", "# Throughput\n");
    assert!(h.model.browser.stale(), "the nested directory changed");
    h.model.refresh_browser();
    let screen = h.screen();
    assert!(screen.contains("throughput"), "{screen}");
    assert!(screen.contains("▾ research"), "still open: {screen}");
    assert_eq!(h.pointed(), "▾ research", "the cursor keeps its row");
    assert!(!h.model.browser.stale());
}

#[test]
fn cached_tasks_sit_between_tracks_and_specs() {
    let mut h = Harness::cached(grouped());
    let screen = h.screen();
    for text in ["── tracks", "── tasks (stale)", "∆ k7f3", "── specs"]
    {
        assert!(screen.contains(text), "`{text}` missing: {screen}");
    }
    let ordered = ["── tracks", "── tasks (stale)", "── specs"]
        .map(|text| screen.find(text).unwrap());
    assert!(
        ordered.windows(2).all(|pair| pair[0] < pair[1]),
        "{ordered:?}"
    );

    h.ch(']');
    assert_eq!(h.pointed(), "∆ k7f3");
    h.ch(']');
    assert_eq!(h.pointed(), "ctx");
    h.ch('r');
    assert_eq!(h.pointed(), "alpha");
}

#[test]
fn task_rows_show_slugs_icons_and_ids_without_slugs() {
    let project = grouped();
    let tasks = vec![
        task_with("b222", None, Status::Draft, None, 10),
        task_with(
            "k7f3",
            Some("sync-pi-store"),
            Status::InProgress,
            Some(Stage::Verify),
            20,
        ),
        task_with("m333", Some("ready-work"), Status::Ready, None, 30),
    ];
    let browser = browser_with_cached_tasks(&project, tasks);
    let mut h = Harness::start_with_browser(project, browser);
    let screen = h.screen();

    // One icon per state: no status word, no stage letter after the slug.
    assert!(screen.contains("? b222"), "{screen}");
    assert!(screen.contains("⊤ k7f3 sync-pi-store"), "{screen}");
    assert!(screen.contains("▪ m333 ready-work"), "{screen}");
    assert!(!screen.contains("Long title for k7f3"), "{screen}");
    assert!(!screen.contains("(in-progress"), "{screen}");
    assert_eq!(
        h.fg_of("⊤ k7f3 sync-pi-store"),
        Some(h.model.theme.task_in_progress.fg.unwrap())
    );
    assert_eq!(
        h.fg_of("▪ m333 ready-work"),
        Some(h.model.theme.task_ready.fg.unwrap())
    );
    assert_eq!(
        h.fg_of("? b222"),
        Some(h.model.theme.task_draft.fg.unwrap())
    );
}

#[test]
fn tasks_are_ordered_by_status_and_recency_with_done_last() {
    let project = Project::new(&[]);
    let tasks = vec![
        task_with("f222", Some("done-old"), Status::Done, None, 40),
        task_with(
            "a222",
            Some("implement-old"),
            Status::InProgress,
            Some(Stage::Implement),
            10,
        ),
        task_with("c222", Some("ready-old"), Status::Ready, None, 20),
        task_with("e222", Some("draft-old"), Status::Draft, None, 30),
        task_with(
            "g222",
            Some("verify-new"),
            Status::InProgress,
            Some(Stage::Verify),
            90,
        ),
        task_with("j222", Some("draft-new"), Status::Draft, None, 70),
        task_with("m222", Some("dropped-old"), Status::Dropped, None, 45),
        task_with("d222", Some("blocked"), Status::Blocked, None, 60),
        task_with("h222", Some("ready-new"), Status::Ready, None, 80),
        task_with("k222", Some("done-new"), Status::Done, None, 100),
        task_with("l222", Some("dropped-new"), Status::Dropped, None, 110),
        task_with("b222", Some("approval"), Status::Approval, None, 50),
    ];
    let browser = browser_with_cached_tasks(&project, tasks);
    let mut h = Harness::start_with_store(project, browser, DownClient);
    let screen = h.screen();
    let ordered = [
        "── tasks (stale)",
        "⊤ g222 verify-new",
        "∆ a222 implement-old",
        "! b222 approval",
        "▪ h222 ready-new",
        "▪ c222 ready-old",
        "⊘ d222 blocked",
        "? j222 draft-new",
        "? e222 draft-old",
        "▸ done  4",
    ];
    let positions: Vec<_> = ordered
        .iter()
        .map(|text| {
            screen
                .find(text)
                .unwrap_or_else(|| panic!("`{text}` missing:\n{screen}"))
        })
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "{positions:?}\n{screen}"
    );
    assert!(!screen.contains("done-old"), "folded away:\n{screen}");
    assert_eq!(h.pointed(), "⊤ g222 verify-new");

    // The done row is a fold the cursor stops on: Enter shows the finished
    // tasks, newest first.
    for _ in 0..7 {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.pointed(), "? e222 draft-old");
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "▸ done  4");
    assert!(
        h.screen().contains("Long title for e222"),
        "the view keeps the task it last previewed"
    );
    h.key(KeyCode::Enter);
    assert_eq!(h.pointed(), "▾ done");
    let screen = h.screen();
    let finished = [
        "⊗ l222 dropped-new",
        "✓ k222 done-new",
        "⊗ m222 dropped-old",
        "✓ f222 done-old",
    ];
    let positions: Vec<_> = finished
        .iter()
        .map(|text| {
            screen
                .find(text)
                .unwrap_or_else(|| panic!("`{text}` missing:\n{screen}"))
        })
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "{positions:?}\n{screen}"
    );
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "⊗ l222 dropped-new");
    h.key(KeyCode::Up);
    assert_eq!(h.pointed(), "▾ done");
    // `←` on the open row folds it again.
    h.key(KeyCode::Left);
    assert_eq!(h.pointed(), "▸ done  4");
}

#[test]
fn folders_and_done_tasks_start_folded_and_enter_opens_them() {
    let project = Project::new(&[("specs/ctx.md", "# Context\n")]);
    fs::create_dir_all(project.dir.path().join("specs/research")).unwrap();
    project.write("specs/research/latency.md", "# Latency\n");
    project.write("specs/research/queue.md", "# Queue\n");
    let tasks = vec![
        task_with(
            "a111",
            Some("working"),
            Status::InProgress,
            Some(Stage::Implement),
            10,
        ),
        task_with("d111", Some("finished"), Status::Done, None, 20),
        task_with("d222", Some("shelved"), Status::Dropped, None, 30),
    ];
    let browser = browser_with_cached_tasks(&project, tasks);
    let mut h = Harness::start_with_store(project, browser, DownClient);

    // Every folder and the finished tasks start folded, each behind a row
    // that counts what is inside.
    let screen = h.screen();
    for text in [
        "── tasks (stale)",
        "∆ a111 working",
        "▸ done  2",
        "── specs",
        "ctx",
        "▸ research  2",
    ] {
        assert!(screen.contains(text), "`{text}` missing: {screen}");
    }
    assert!(
        !screen.contains("latency") && !screen.contains("finished"),
        "folded away: {screen}"
    );
    assert_eq!(h.pointed(), "∆ a111 working");

    // The cursor stops on the done row without a preview; Enter opens it.
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "▸ done  2");
    assert!(
        h.screen().contains("Long title for a111"),
        "the view keeps its task"
    );
    h.key(KeyCode::Enter);
    assert_eq!(h.pointed(), "▾ done");
    let screen = h.screen();
    assert!(
        screen.contains("⊗ d222 shelved") && screen.contains("✓ d111 finished"),
        "{screen}"
    );

    // `s` lands on the first specs row, a file; the folder below opens the
    // same way, and its files go by their own name.
    h.ch('s');
    assert_eq!(h.pointed(), "ctx");
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "▸ research  2");
    h.key(KeyCode::Enter);
    assert_eq!(h.pointed(), "▾ research");
    let screen = h.screen();
    assert!(
        screen.contains("latency") && screen.contains("queue"),
        "{screen}"
    );
    h.key(KeyCode::Down);
    assert_eq!(h.pointed(), "latency");
    assert!(h.screen().contains("/specs/research/latency.md"));
    // `←` goes up to the folder's row, then closes it; the view keeps the file.
    h.key(KeyCode::Left);
    assert_eq!(h.pointed(), "▾ research");
    h.key(KeyCode::Left);
    assert_eq!(h.pointed(), "▸ research  2");
    assert!(h.screen().contains("/specs/research/latency.md"));
    assert!(!h.screen().contains("queue"));
    // A reload finds the folder as the operator left it.
    h.project.write("specs/research/third.md", "# Third\n");
    h.model.refresh_browser();
    assert_eq!(h.pointed(), "▸ research  3");
    assert!(!h.screen().contains("queue"));
}

#[test]
fn stored_task_header_says_what_the_task_waits_for() {
    // (status, stage, blocked reason, approved, wait line, status in the
    // header, the icon that leads both the header and the list row)
    let cases = [
        (
            Status::Draft,
            None,
            None,
            false,
            "waits for your approval (a)",
            "draft",
            "?",
        ),
        (
            Status::Draft,
            None,
            None,
            true,
            "approved: waits for the agent",
            "draft · approved",
            "◉",
        ),
        (
            Status::Ready,
            None,
            None,
            false,
            "waits to start",
            "ready",
            "▪",
        ),
        (
            Status::InProgress,
            Some(Stage::Verify),
            None,
            false,
            "in progress (verify)",
            "in-progress/verify",
            "⊤",
        ),
        (
            Status::Approval,
            None,
            None,
            false,
            "waits for your acceptance",
            "approval",
            "!",
        ),
        (
            Status::Blocked,
            None,
            Some("waiting for api"),
            false,
            "blocked: waiting for api",
            "blocked",
            "⊘",
        ),
    ];
    for (status, stage, reason, approved, expected, shown, icon) in cases {
        let project = Project::new(&[]);
        let mut task = task_with("k7f3", Some("wait-task"), status, stage, 2);
        task.blocked_reason = reason.map(str::to_string);
        task.approved = approved;
        let browser = online_browser(&project, task.clone());
        let store = MemoryStore::new(task);
        let mut h = Harness::start_with_store(project, browser, store);
        h.ch(']');
        h.settle_store();
        let screen = h.screen();
        assert!(screen.contains(expected), "`{expected}` missing:\n{screen}");
        assert_eq!(h.fg_of(expected), Some(h.model.theme.muted.fg.unwrap()));
        // The header keeps the words and leads them with the row's icon.
        let header =
            format!("{icon} k7f3 · wait-task · {shown} · feature · p1 · v3");
        assert!(screen.contains(&header), "`{header}` missing:\n{screen}");
        assert!(
            screen.contains(&format!("{icon} k7f3 wait-task")),
            "{screen}"
        );
    }
}

#[test]
fn a_failed_task_refresh_keeps_the_rows_and_only_marks_the_group_stale() {
    let mut h = Harness::cached(grouped());
    let good = FakeClient::new(Ok(TaskList {
        tasks: vec![stored_task()],
    }));
    assert!(h.refresh_tasks(&good));
    let screen = h.screen();
    assert!(screen.contains("── tasks "), "{screen}");
    assert!(!screen.contains("tasks (stale)"), "{screen}");

    let down = FakeClient::new(Err("server unavailable".into()));
    assert!(h.refresh_tasks(&down));
    assert_eq!(down.calls.get(), 1);
    let screen = h.screen();
    assert!(screen.contains("── tasks (stale)"), "{screen}");
    assert!(screen.contains("∆ k7f3"), "{screen}");
    assert_eq!(h.bar(), FILES_HINT, "no error dialog or notice");
    assert!(!h.shows_box("comment"));
    assert!(!h.shows_box("help"));
    assert!(!h.shows_box("quit"));

    // The ordinary reload tick does not hammer a failing server.
    assert!(!h.model.tick_with_client(&down));
    assert_eq!(down.calls.get(), 1);
}

#[test]
fn a_stored_write_reports_pending_then_its_refusal_without_blocking_keys() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    store.set_fail(true);
    store.set_delay(Duration::from_millis(80));

    h.key(KeyCode::Char(' '));
    assert!(h.model.store_pending());
    h.ch('?');
    assert!(h.shows_box("help"), "keys still run while the worker waits");
    h.key(KeyCode::Esc);
    h.settle_store();

    assert!(!h.model.store_pending());
    assert_eq!(h.model.store_error(), "server unavailable");
    let screen = h.screen();
    assert!(screen.contains("── tasks (stale)"), "{screen}");
    assert!(screen.contains("∆ k7f3"), "{screen}");
    assert!(h.bar().contains("server unavailable"), "{}", h.bar());
}

#[test]
fn opening_a_stored_task_shows_its_view_and_refreshes_from_the_worker() {
    let project = grouped();
    let mut cached = stored_task();
    cached.title = "Cached task".into();
    cached.body = "## Plan\n\n- [ ] cached item\n".into();
    let browser = online_browser(&project, cached);
    let mut remote = stored_task();
    remote.slug = Some("show-stored-tasks".into());
    let store = MemoryStore::new(remote);
    let mut h = Harness::start_with_store(project, browser, store);

    h.ch(']');
    assert!(
        h.screen().contains("Cached task"),
        "cached body opens at once"
    );
    h.settle_store();

    let screen = h.screen();
    for text in [
        "k7f3 · Show stored tasks",
        "∆ k7f3 · show-stored-tasks · in-progress/implement · feature · p1 · v3",
        "in progress (implement)",
        "owner: worker-2",
        "labels: api, task-store",
        "plan: 0/2 · acceptance: 0/1",
        "[ ] one",
        "[ ] two",
        "[ ] works",
        "Timeline · no events",
    ] {
        assert!(screen.contains(text), "`{text}` missing: {screen}");
    }
    assert!(
        !screen.contains("kind: feature"),
        "the old field dump is gone"
    );
    assert!(
        !screen.contains("assignee:"),
        "the owner is named as `task show` names it:\n{screen}"
    );
    assert!(
        !screen.contains("cached item"),
        "the worker result replaced it"
    );
    assert!(h.bar().contains("d delete closed task"), "{}", h.bar());
    assert_eq!(h.model.stored_view().unwrap().task.version, 3);
    assert_eq!(h.read("specs/ctx.md"), MIX);
}

#[test]
fn startup_refresh_heals_a_higher_cached_version_and_edits_at_the_store_version() {
    let project = grouped();
    let mut cached = stored_task();
    cached.title = "Cloud copy".into();
    cached.version = 10;
    cached.updated = 100;
    let browser = browser_with_cached_task(&project, cached);
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());

    h.ch(']');
    assert!(h.screen().contains("Cloud copy"), "cached rows open first");
    h.settle_store();

    assert_eq!(h.model.stored_view().unwrap().task.version, 3);
    assert!(h.screen().contains("k7f3 · Show stored tasks"));
    assert!(h.screen().contains("v3"));
    assert!(!h.screen().contains("Cloud copy"));

    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    h.key(KeyCode::Char(' '));
    h.settle_store();
    assert_eq!(store.posts()[0].1["version"], 3);
}

#[test]
fn a_conflict_reloads_a_lower_store_version_into_the_cache_and_open_view() {
    let project = grouped();
    let mut initial = stored_task();
    initial.version = 10;
    initial.updated = 20;
    let browser = online_browser(&project, initial.clone());
    let store = MemoryStore::new(initial);
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    assert_eq!(h.model.stored_view().unwrap().task.version, 10);

    let mut current = stored_task();
    current.title = "Pi copy".into();
    current.version = 3;
    current.updated = 5;
    current.body =
        "## Plan\n\n- [ ] from the pi\n\n## Acceptance\n\n- [ ] works\n".into();
    store.replace(current.clone());
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    h.key(KeyCode::Char(' '));
    h.settle_store();

    let footer = h.bar();
    assert!(footer.contains("stale version 10"), "{footer}");
    assert!(footer.contains("current is 3"), "{footer}");
    assert!(footer.contains("reloaded from the store"), "{footer}");
    assert_eq!(h.model.stored_view().unwrap().task, current);
    assert!(h.screen().contains("Pi copy"));
    assert!(h.screen().contains("from the pi"));
    assert!(store.posts().is_empty(), "the stale write sent no post");

    assert_eq!(h.model.task_view().unwrap().target(), Some((1, Some(0))));
    assert_eq!(h.framed(), "[ ] from the pi");
    h.key(KeyCode::Char(' '));
    assert!(h.model.store_pending(), "{}", h.bar());
    h.settle_store();
    let footer = h.bar();
    assert_eq!(store.posts().len(), 1, "{footer}");
    assert_eq!(store.posts()[0].1["version"], 3);
}

#[test]
fn space_ticks_and_unticks_the_stored_checkbox_with_its_version() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();

    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    store.set_delay(Duration::from_millis(80));
    h.key(KeyCode::Char(' '));
    assert!(h.model.store_pending());
    assert!(h.bar().contains("saving 1…"), "{}", h.bar());
    h.settle_store();
    assert!(h.screen().contains("[x] one"));
    assert_eq!(
        store.body(),
        stored_task().body.replace("- [ ] one", "- [x] one")
    );

    h.key(KeyCode::Char(' '));
    h.settle_store();
    assert!(h.screen().contains("[ ] one"));
    let posts = store.posts();
    assert_eq!(posts.len(), 2);
    assert_eq!(
        posts[0].0,
        specdev_api::routes::TASK_SET.replace("{id}", "k7f3")
    );
    assert_eq!(posts[0].1["version"], 3);
    assert_eq!(posts[1].1["version"], 4);
    assert_eq!(h.model.stored_view().unwrap().task.version, 5);
}

#[test]
fn m_does_nothing_on_a_stored_task() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    let before = h.model.stored_view().unwrap().task.clone();

    h.ch('m');

    assert_eq!(h.bar(), TASK_BLOCK_HINT);
    assert!(!h.shows_box("advance k7f3"));
    assert!(!h.composing());
    assert!(store.posts().is_empty());
    assert_eq!(h.model.stored_view().unwrap().task, before);
}

#[test]
fn a_stored_remark_lands_as_a_caret_line() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);

    h.ch('c');
    assert!(h.composing());
    h.type_text("why one?");
    h.key(KeyCode::Enter);
    h.settle_store();

    // Under the picked item, indented to its text, like a Markdown file.
    assert_eq!(
        store.body(),
        stored_task()
            .body
            .replace("- [ ] one\n", "- [ ] one\n  ^^^ why one?\n")
    );
    assert!(h.screen().contains("^^^ why one?"));
    let posts = store.posts();
    assert_eq!(posts[0].1["version"], 3);
}

#[test]
fn enter_rewords_and_d_deletes_a_stored_remark_through_versioned_writes() {
    let project = grouped();
    let mut task = stored_task();
    task.body = task
        .body
        .replace("- [ ] one\n", "- [ ] one\n  ^^^ old note\n");
    let browser = online_browser(&project, task.clone());
    let store = MemoryStore::new(task);
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);

    h.key(KeyCode::Enter);
    assert!(h.shows_box("edit remark"));
    assert_eq!(h.typed(), "old note");
    h.type_text(" plus");
    h.key(KeyCode::Enter);
    h.settle_store();
    assert!(store.body().contains("  ^^^ old note plus\n"));
    assert_eq!(store.posts()[0].1["version"], 3);

    h.ch('c');
    assert!(h.shows_box("comment on item"));
    assert_eq!(h.typed(), "", "c adds even when a remark is open");
    h.key(KeyCode::Esc);
    h.ch('d');
    assert!(h.shows_box("delete remark"));
    h.ch('y');
    h.settle_store();
    assert!(!store.body().contains("^^^ old note plus"));
    assert_eq!(store.posts()[1].1["version"], 4);
    assert_eq!(
        store.posts()[1].0,
        specdev_api::routes::TASK_SET.replace("{id}", "k7f3")
    );
}

#[test]
fn enter_on_a_stored_answer_adds_a_follow_up_below_it() {
    let project = grouped();
    let mut task = stored_task();
    task.body = format!("{}\npara\n\n^^^ asked\n\n&&& answered\n", task.body);
    let browser = online_browser(&project, task.clone());
    let store = MemoryStore::new(task);
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    // Land on the last block, the answer marker.
    let last = h
        .model
        .task_view()
        .unwrap()
        .body_doc()
        .unwrap()
        .blocks
        .len()
        - 1;
    for _ in 0..last {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.framed(), "&&& answered");
    h.key(KeyCode::Enter);
    assert!(h.shows_box("comment"));
    assert!(h.screen().contains("│ para"));
    h.type_text("follow-up");
    h.key(KeyCode::Enter);
    h.settle_store();
    assert!(store.body().contains("&&& answered\n\n^^^ follow-up\n"));
}

#[test]
fn d_refuses_an_answered_stored_remark() {
    let project = grouped();
    let mut task = stored_task();
    task.body = task
        .body
        .replace("- [ ] one\n", "- [ ] one\n  ^^^ asked\n  &&& answered\n");
    let browser = online_browser(&project, task.clone());
    let store = MemoryStore::new(task);
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    h.ch('d');
    assert!(!h.shows_box("delete remark"));
    assert!(h.bar().contains("answered remarks stay"), "{}", h.bar());
    assert!(store.posts().is_empty());
}

#[test]
fn a_stored_edit_is_muted_while_pending_and_normal_after_confirmation() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    store.set_delay(Duration::from_millis(300));

    h.ch('c');
    h.type_text("pending note");
    h.key(KeyCode::Enter);
    assert!(h.screen().contains("^^^ pending note"));
    assert!(h.bar().contains("saving 1…"), "{}", h.bar());
    assert_eq!(h.fg_of("^^^ pending note"), h.model.theme.muted.fg);
    h.settle_store();
    assert_eq!(h.fg_of("^^^ pending note"), h.model.theme.remark.fg);
    assert!(h.bar().contains("saved"), "{}", h.bar());
}

#[test]
fn a_refused_stored_edit_reverts_to_the_last_confirmed_body() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    store.set_fail(true);

    h.ch('c');
    h.type_text("must roll back");
    h.key(KeyCode::Enter);
    assert!(h.screen().contains("^^^ must roll back"));
    h.settle_store();
    assert!(!h.screen().contains("^^^ must roll back"));
    assert_eq!(h.model.stored_view().unwrap().task.body, stored_task().body);
    assert!(h.bar().contains("server unavailable"), "{}", h.bar());
}

#[test]
fn two_quick_stored_ticks_queue_and_rebase_in_order() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    store.set_delay(Duration::from_millis(150));

    h.key(KeyCode::Char(' '));
    h.key(KeyCode::Char(' '));
    assert_eq!(h.model.store_pending_count(), 2);
    assert!(h.bar().contains("saving 2…"), "{}", h.bar());
    assert!(!h.bar().contains("saving…"), "the second edit was refused");
    h.settle_store();
    let posts = store.posts();
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[0].1["version"], 3);
    assert_eq!(posts[1].1["version"], 4);
    assert_eq!(store.body(), stored_task().body);
    assert!(h.screen().contains("[ ] one"));
}

#[test]
fn a_never_opens_a_comment_composer_or_writes_a_timeline_comment() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    // A comment an agent left before stays in the timeline.
    store.state.lock().unwrap().events = vec![TaskEvent {
        id: "event-1".into(),
        task: "k7f3".into(),
        at: chrono::Utc::now().timestamp_millis(),
        actor: "agent".into(),
        kind: EventKind::Comment,
        body: "starting on the list".into(),
        data: Value::Null,
    }];
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    assert!(
        h.screen().contains("agent comment: starting on the list"),
        "{}",
        h.screen()
    );

    // On a task that is no draft, `a` only says so: no composer, no write.
    h.ch('a');
    assert!(!h.composing());
    assert!(!h.shows_box("task comment"));
    assert!(!h.shows_box("approve draft"));
    assert!(
        h.bar()
            .contains("only a draft is approved; k7f3 is in-progress"),
        "{}",
        h.bar()
    );
    assert!(store.posts().is_empty());

    // A note on a task is a `^^^` remark in its body: `c` still writes one.
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    h.ch('c');
    assert!(h.shows_box("comment on item"));
    h.type_text("looks good");
    h.key(KeyCode::Enter);
    h.settle_store();
    let posts = store.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(
        posts[0].0,
        specdev_api::routes::TASK_SET.replace("{id}", "k7f3")
    );
    assert!(store.body().contains("  ^^^ looks good\n"));
    assert!(h.screen().contains("^^^ looks good"));
}

#[test]
fn approved_drafts_are_marked_in_the_tasks_list() {
    let project = grouped();
    let mut approved =
        task_with("b222", Some("add-search-filters"), Status::Draft, None, 10);
    approved.approved = true;
    let mut started = task_with(
        "c333",
        Some("retry-uploads"),
        Status::InProgress,
        Some(Stage::Implement),
        20,
    );
    // True in the store, but the task is past draft: no mark.
    started.approved = true;
    let tasks = vec![
        started,
        task_with("a444", Some("fresh-draft"), Status::Draft, None, 30),
        approved,
    ];
    let browser = browser_with_cached_tasks(&project, tasks);
    let mut h = Harness::start_with_browser(project, browser);
    let screen = h.screen();
    // The icon says it: no `approved` word after the slug, and no stage letter.
    assert!(screen.contains("◉ b222 add-search-filters"), "{screen}");
    assert!(screen.contains("? a444 fresh-draft"), "{screen}");
    assert!(screen.contains("∆ c333 retry-uploads"), "{screen}");
    assert!(!screen.contains(" approved"), "{screen}");
    // An approved draft wears the green of the old word; a draft keeps gray.
    assert_eq!(
        h.fg_of("◉ b222"),
        Some(h.model.theme.checkbox_done.fg.unwrap())
    );
    assert_eq!(
        h.fg_of("? a444"),
        Some(h.model.theme.task_draft.fg.unwrap())
    );
    assert_eq!(
        h.fg_of("∆ c333"),
        Some(h.model.theme.task_in_progress.fg.unwrap())
    );
}

#[test]
fn upper_l_shows_the_legend_of_task_icons_from_the_files_pane_and_the_view() {
    let mut h = Harness::cached(grouped());
    // The plain `l` is vim-right: it moves to the view, not to the legend.
    h.ch('l');
    assert!(!h.shows_box("legend"), "lowercase l is no legend");
    h.key(KeyCode::Left);

    h.ch('L');
    assert!(h.shows_box("legend"));
    assert!(h.has_line("task icons"));
    // Every icon of the table, in its list color, with its meaning.
    for line in [
        "?  draft · waits for your approval",
        "◉  approved draft · waits for the agent",
        "▪  ready · waits to start",
        "∆  in progress · implement: the agent builds it",
        "⊤  in progress · verify: the agent runs the checks",
        "◊  in progress · review: findings are checked",
        "↩  in progress · fix: the agent reworks it",
        "!  approval · waits for your acceptance",
        "⊘  blocked · stuck until the blocker is gone",
        "✓  done · closed, its summary in the changelog",
        "⊗  dropped · not wanted",
    ] {
        assert!(h.has_line(line), "`{line}` missing");
    }
    assert_eq!(
        h.fg_of("?  draft"),
        Some(h.model.theme.task_draft.fg.unwrap())
    );
    assert_eq!(
        h.fg_of("◉  approved draft"),
        Some(h.model.theme.checkbox_done.fg.unwrap())
    );
    assert_eq!(
        h.fg_of("!  approval"),
        Some(h.model.theme.task_approval.fg.unwrap())
    );
    assert_eq!(h.bar(), FILES_HINT, "the pane's hint stays under the box");

    // Any key closes it, and does only that: no composer, no quit.
    h.ch('c');
    assert!(!h.shows_box("legend"), "closed");
    assert!(!h.composing(), "`c` on the legend comments nothing");
    assert!(!h.quit());
    h.ch('L');
    h.key(KeyCode::Esc);
    assert!(!h.shows_box("legend"));
    assert!(!h.quit());

    // From the view, over the open stored task; `q` closes the legend only.
    // The cache is stale here, so the bar says so in front of the hint.
    h.ch('t');
    h.key(KeyCode::Right);
    assert!(h.bar().ends_with(hint(TASK_BLOCK_HINT)));
    h.ch('L');
    assert!(h.shows_box("legend"));
    assert!(h.bar().ends_with(hint(TASK_BLOCK_HINT)));
    h.ch('q');
    assert!(!h.shows_box("legend"));
    assert!(!h.quit());
    assert!(!h.shows_box("quit"));
    assert!(h.bar().ends_with(hint(TASK_BLOCK_HINT)));
}

fn stored_draft() -> Task {
    Task {
        status: Status::Draft,
        stage: None,
        slug: Some("approve-draft".into()),
        ..stored_task()
    }
}

#[test]
fn a_approves_a_draft_after_a_yes() {
    let project = grouped();
    let browser = online_browser(&project, stored_draft());
    let store = MemoryStore::new(stored_draft());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    let screen = h.screen();
    assert!(screen.contains("waits for your approval (a)"), "{screen}");
    assert!(
        screen.contains("? k7f3 · approve-draft · draft · feature · p1 · v3"),
        "{screen}"
    );
    assert!(!screen.contains("approved"), "{screen}");

    // The key that used to approve is gone: nothing opens, nothing is sent.
    let before = h.bar();
    h.ch('A');
    assert!(!h.shows_box("approve draft"));
    assert!(!h.composing());
    assert_eq!(h.bar(), before);
    assert!(store.posts().is_empty());

    // `n` and Esc leave it a draft and send nothing; the box says what
    // approving does.
    for answer in [KeyCode::Char('n'), KeyCode::Esc] {
        h.ch('a');
        assert!(h.shows_box("approve draft"));
        assert!(h.has_line("Approve k7f3?"));
        assert!(h.has_line("Show stored tasks"));
        assert!(h.has_line(
            "Records your approval. The agent may then move it draft → ready and start the work."
        ));
        assert!(h.has_line("Open ^^^ remarks still block that move."));
        assert!(h.has_line("y yes   n no   esc cancel"));
        assert!(!h.composing(), "`a` opens no comment composer");
        assert_eq!(
            h.bar(),
            bar("approve k7f3?", "y approve · n or Esc leaves it a draft")
        );
        h.key(answer);
        assert!(!h.shows_box("approve draft"));
        assert!(h.bar().contains("still a draft"), "{}", h.bar());
    }
    assert!(store.posts().is_empty());

    // From the view too: `y` approves at the version on screen.
    h.key(KeyCode::Right);
    h.ch('a');
    h.ch('y');
    assert!(h.bar().contains("saving 1…"), "{}", h.bar());
    h.settle_store();
    let posts = store.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(
        posts[0].0,
        specdev_api::routes::TASK_APPROVE.replace("{id}", "k7f3")
    );
    assert_eq!(posts[0].1, json!({ "version": 3 }));
    assert!(h.model.stored_view().unwrap().task.approved);
    // The approval shows: a notice, the header, and the task's row. The
    // header keeps the words; the row's icon changes, gray to green.
    assert_eq!(
        h.bar(),
        bar("k7f3 approved: the agent can now start it", TASK_BLOCK_HINT)
    );
    let screen = h.screen();
    assert!(
        screen.contains(
            "◉ k7f3 · approve-draft · draft · approved · feature · p1 · v4"
        ),
        "{screen}"
    );
    assert!(screen.contains("approved: waits for the agent"), "{screen}");
    assert!(screen.contains("◉ k7f3 approve-draft"), "{screen}");
    assert_eq!(
        h.fg_of("◉ k7f3 approve-draft"),
        Some(h.model.theme.checkbox_done.fg.unwrap())
    );

    // Again: refused, and nothing more is sent.
    h.ch('a');
    assert!(!h.shows_box("approve draft"));
    assert!(h.bar().contains("k7f3 is already approved"), "{}", h.bar());
    h.ch('A');
    assert!(!h.shows_box("approve draft"));
    assert!(!h.composing());
    assert_eq!(store.posts().len(), 1);
}

#[test]
fn files_delete_confirms_a_done_task_and_previews_the_neighbor() {
    let project = grouped();
    let task = task_with("k7f3", Some("finished-work"), Status::Done, None, 2);
    let browser = online_browser(&project, task.clone());
    let store = MemoryStore::new(task);
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.ch('d');
    assert!(!h.shows_box("delete task"), "the fold cannot be deleted");
    h.key(KeyCode::Enter);
    h.key(KeyCode::Down);
    h.settle_store();

    for answer in [KeyCode::Char('n'), KeyCode::Esc] {
        h.ch('d');
        assert!(h.shows_box("delete task"));
        let screen = h.screen();
        assert!(screen.contains("Delete task k7f3 finished-work?"));
        assert!(screen.contains("Long title for k7f3"));
        assert!(
            screen.contains("Its timeline and links go too; this can't be undone.")
        );
        assert!(screen.contains("y yes   n no   esc cancel"));
        assert!(
            h.bar().contains(
                "delete task k7f3 finished-work?  — y delete · n or Esc keeps it"
            ),
            "{}",
            h.bar()
        );
        h.key(answer);
        assert!(!h.shows_box("delete task"));
        assert!(h.screen().contains("finished-work"));
    }
    assert!(store.posts().is_empty());

    h.ch('d');
    h.ch('y');
    h.settle_store();
    assert_eq!(
        store.posts(),
        vec![(
            specdev_api::routes::TASK_DELETE.replace("{id}", "k7f3"),
            json!({ "version": 3 }),
        )]
    );
    assert!(!h.screen().contains("finished-work"));
    assert!(h.screen().contains("▶ ctx"), "{}", h.screen());
    assert!(h.screen().contains("Current Task Context: x"));
    assert!(h.bar().contains("task k7f3 deleted"), "{}", h.bar());
    let snapshot = Cache::load_from(
        crate::calllog::project(h.project.dir.path()),
        &h.project.dir.path().join("cache"),
    );
    assert!(snapshot.tasks.is_empty());
}

#[test]
fn files_delete_refuses_an_open_task() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.ch('d');
    assert!(!h.shows_box("delete task"));
    assert!(
        h.bar().contains(
            "only done or dropped tasks can be deleted; k7f3 is in-progress"
        ),
        "{}",
        h.bar()
    );
    assert!(store.posts().is_empty());
}

#[test]
fn files_delete_reports_a_version_conflict_and_keeps_the_task() {
    let project = grouped();
    let mut task = task_with("k7f3", Some("finished-work"), Status::Done, None, 2);
    let browser = online_browser(&project, task.clone());
    let store = MemoryStore::new(task.clone());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.key(KeyCode::Enter);
    h.key(KeyCode::Down);
    h.settle_store();
    h.ch('d');
    task.version += 1;
    store.replace(task);
    h.ch('y');
    h.settle_store();
    assert_eq!(store.posts().len(), 1);
    assert!(h.bar().contains("conflict"), "{}", h.bar());
    assert!(h.screen().contains("finished-work"));
    assert_eq!(h.model.stored_view().unwrap().task.version, 4);
}

#[test]
fn files_delete_without_confirmation_sends_immediately_for_a_dropped_task() {
    let project = Project::new(&[
        ("specdev.toml", "[tui]\nconfirm_delete = false\n"),
        ("specs/ctx.md", MIX),
    ]);
    let task = task_with("k7f3", Some("shelved-work"), Status::Dropped, None, 2);
    let browser = online_browser(&project, task.clone());
    let store = MemoryStore::new(task);
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.settle_store();
    h.ch('d');
    assert!(!h.shows_box("delete task"));
    h.settle_store();
    assert_eq!(store.posts().len(), 1);
    assert!(!h.screen().contains("shelved-work"));
    assert!(h.bar().contains("task k7f3 deleted"), "{}", h.bar());
}

#[test]
fn files_delete_refuses_an_offline_task() {
    let project = grouped();
    let task = task_with("k7f3", Some("finished-work"), Status::Done, None, 2);
    let browser = online_browser(&project, task.clone());
    let store = MemoryStore::new(task);
    store.set_fail(true);
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.key(KeyCode::Enter);
    h.key(KeyCode::Down);
    h.settle_store();
    h.ch('d');
    assert!(!h.shows_box("delete task"));
    assert!(h.bar().contains("offline: read only"), "{}", h.bar());
    assert!(store.posts().is_empty());
}

#[test]
fn a_refuses_a_non_draft_or_open_remarks() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.ch('a');
    assert!(!h.shows_box("approve draft"));
    assert!(
        h.bar()
            .contains("only a draft is approved; k7f3 is in-progress"),
        "{}",
        h.bar()
    );

    let mut remarked = stored_draft();
    remarked.body = "## Plan\n\n- [ ] one\n\n^^^ why one?\n".into();
    let project = grouped();
    let browser = online_browser(&project, remarked.clone());
    let store = MemoryStore::new(remarked);
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.ch('a');
    assert!(!h.shows_box("approve draft"));
    assert!(
        h.bar()
            .contains("1 open ^^^ remark(s): wait for the answers, then approve"),
        "{}",
        h.bar()
    );
    assert!(store.posts().is_empty());
}

#[test]
fn a_transport_failure_marks_the_stored_task_offline() {
    let project = grouped();
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);

    store.set_fail(true);
    h.key(KeyCode::Char(' '));
    h.settle_store();
    let footer = h.bar();
    assert!(footer.contains("stale"), "{footer}");
    assert!(footer.contains("server unavailable"), "{footer}");

    h.key(KeyCode::Char(' '));
    let footer = h.bar();
    assert!(footer.contains("offline: read only"), "{footer}");
    assert!(!h.model.store_pending());
    assert!(store.posts().is_empty());
    assert_eq!(store.body(), stored_task().body);
}

#[test]
fn offline_stored_tasks_show_stale_and_block_every_edit() {
    let project = grouped();
    let browser = cached_browser(&project);
    let store = MemoryStore::new(stored_task());
    store.set_fail(true);
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.ch(']');
    h.settle_store();
    assert!(h.bar().contains("stale"), "{}", h.bar());
    assert!(h.bar().contains("server unavailable"), "{}", h.bar());

    h.key(KeyCode::Right);
    assert!(
        !h.bar().contains("server unavailable"),
        "the next key clears it"
    );
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    for code in [KeyCode::Char(' '), KeyCode::Char('c'), KeyCode::Char('a')] {
        h.key(code);
        let footer = h.bar();
        assert!(footer.contains("stale"), "{footer}");
        assert!(footer.contains("offline: read only"), "{footer}");
        assert!(!h.composing());
        assert!(!h.model.store_pending());
    }
    assert!(store.posts().is_empty());
    assert_eq!(store.body(), stored_task().body);
    assert_eq!(h.model.stored_view().unwrap().task.body, stored_task().body);
    assert!(h.bar().contains(hint(TASK_ITEM_HINT)));
}

#[test]
fn r_s_and_brackets_jump_between_groups_of_files() {
    let mut h = Harness::start(grouped());
    h.ch('s');
    assert_eq!(h.pointed(), "ctx");
    h.ch('r');
    assert_eq!(h.pointed(), "alpha");
    // From the view too: the jump lands back in the files pane.
    h.key(KeyCode::Right);
    assert_eq!(h.bar(), BLOCK_HINT);
    h.ch('s');
    assert_eq!(h.pointed(), "ctx");
    assert_eq!(h.bar(), FILES_HINT);
    // `[` and `]` go to the previous and the next group, and stop at the ends.
    h.ch('[');
    assert_eq!(h.pointed(), "alpha");
    h.ch('[');
    assert_eq!(h.pointed(), "alpha");
    h.ch(']');
    assert_eq!(h.pointed(), "ctx");
    h.key(KeyCode::Right);
    h.ch('[');
    assert_eq!(h.pointed(), "alpha");
    assert_eq!(h.bar(), FILES_HINT);
    h.ch(']');
    assert_eq!(h.pointed(), "ctx");
    h.ch(']');
    assert_eq!(h.pointed(), "ctx", "no group after specs");
}

#[test]
fn a_jump_to_an_empty_group_says_so() {
    let mut h = Harness::on("para\n");
    h.ch('r');
    assert_eq!(h.bar(), bar("no tracks files", FILES_HINT));
    assert_eq!(h.pointed(), "ctx", "the cursor keeps its file");
}

#[test]
fn enter_and_the_arrows_switch_between_the_panes() {
    let mut h = Harness::on(MIX);
    // Left in the files pane goes nowhere.
    h.key(KeyCode::Left);
    assert_eq!(h.bar(), FILES_HINT);
    assert_eq!(h.framed(), "", "nothing in the view is framed");
    // →, Enter and `g` focus the view, on its first block; ← returns.
    h.key(KeyCode::Right);
    assert_eq!(h.bar(), BLOCK_HINT);
    assert_eq!(h.framed(), "Current Task Context: x");
    h.key(KeyCode::Left);
    assert_eq!(h.bar(), FILES_HINT);
    h.key(KeyCode::Enter);
    assert_eq!(h.bar(), BLOCK_HINT);
    h.key(KeyCode::Left);
    assert_eq!(h.bar(), FILES_HINT);
    h.ch('g');
    assert_eq!(h.bar(), BLOCK_HINT);
    assert_eq!(h.framed(), "Current Task Context: x");
}

#[test]
fn page_keys_page_the_files_pane() {
    const FILES: usize = 30;
    let project = Project::new(&[]);
    for n in 0..FILES {
        project.write(&format!("specs/s{n:02}.md"), "x\n");
    }
    let mut h = Harness::start(project);
    let name = |n: usize| format!("s{n:02}");
    assert_eq!(h.pointed(), name(0));
    // One page is the pane's rows, and the cursor lands on a file.
    h.key(KeyCode::PageDown);
    assert_eq!(h.pointed(), name(ROWS));
    h.key(KeyCode::PageDown);
    assert_eq!(h.pointed(), name(FILES - 1), "clamped to the last file");
    h.key(KeyCode::PageUp);
    assert_eq!(h.pointed(), name(FILES - ROWS - 1));
    h.key(KeyCode::PageUp);
    assert_eq!(h.pointed(), name(0), "the first file is as far as it goes");
    h.key(KeyCode::PageUp);
    assert_eq!(h.pointed(), name(0));
}

#[test]
fn page_keys_page_the_view_by_blocks() {
    let content = (0..40).map(|n| format!("p{n}\n\n")).collect::<String>();
    let mut h = Harness::on(&content);
    h.key(KeyCode::Right);
    let block = |h: &mut Harness| h.framed();
    assert_eq!(block(&mut h), "p0");
    // One-line blocks sit two rows apart, and the framed one takes two rows
    // more: a page of ROWS rows down from p0 is p12, then p24, then p36,
    // and the last block after that.
    h.key(KeyCode::PageDown);
    assert_eq!(block(&mut h), "p12");
    h.key(KeyCode::PageDown);
    assert_eq!(block(&mut h), "p24");
    h.key(KeyCode::PageDown);
    assert_eq!(block(&mut h), "p36");
    h.key(KeyCode::PageDown);
    assert_eq!(block(&mut h), "p39");
    h.key(KeyCode::PageDown);
    assert_eq!(block(&mut h), "p39", "the last block is as far as it goes");
    // Back up the same way: a page above p39 is p26, then p13, then p0.
    h.key(KeyCode::PageUp);
    assert_eq!(block(&mut h), "p26");
    h.key(KeyCode::PageUp);
    assert_eq!(block(&mut h), "p13");
    h.key(KeyCode::PageUp);
    assert_eq!(block(&mut h), "p0");
    h.key(KeyCode::PageUp);
    assert_eq!(block(&mut h), "p0");
}

#[test]
fn the_view_scrolls_only_to_keep_the_cursor_in_view() {
    let content = (0..40).map(|n| format!("p{n}\n\n")).collect::<String>();
    let mut h = Harness::on(&content);
    h.key(KeyCode::Right);
    // While the cursor stays inside the first page, nothing scrolls.
    for _ in 0..10 {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.framed(), "p10");
    assert!(
        h.has_line("p0") && h.has_line("p10"),
        "the first block is still on screen"
    );
    // Once it would leave the window, the view follows it.
    for _ in 0..20 {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.framed(), "p30");
    assert!(h.has_line("p30"));
    assert!(!h.has_line("p0"), "the first page is scrolled away");
    // A step back inside the window scrolls nothing.
    h.key(KeyCode::Up);
    assert_eq!(h.framed(), "p29");
    assert!(!h.has_line("p0"));
    // Back at the top, the first block is on screen again.
    for _ in 0..29 {
        h.key(KeyCode::Up);
    }
    assert_eq!(h.framed(), "p0");
    assert!(h.has_line("p0"));
}

#[test]
fn greater_than_enters_item_mode_and_the_arrows_walk_the_items() {
    let mut h = Harness::on(MIX);
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Down);
    let list = "[ ] one\n[ ] two\n^^^ why two";
    assert_eq!(h.framed(), list, "the cursor frames the whole list");
    // `>` puts the cursor on the first item.
    h.ch('>');
    assert_eq!(h.bar(), ITEM_HINT);
    assert_eq!(h.framed(), "[ ] one");
    // The frame takes the item and its remarks.
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "[ ] two\n^^^ why two");
    // Past the last item, the cursor leaves the list for the block below.
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "```rust\nlet a = 1;\n```");
    assert_eq!(h.bar(), BLOCK_HINT);
    // Back up: onto the list as a whole; → steps in like `>`.
    h.key(KeyCode::Up);
    assert_eq!(h.framed(), list);
    h.key(KeyCode::Right);
    assert_eq!(h.framed(), "[ ] one");
    // Past the first item, the cursor leaves the list for the block above.
    h.key(KeyCode::Up);
    assert_eq!(h.framed(), "para one");
    assert_eq!(h.bar(), BLOCK_HINT);
    // Paging leaves item mode as well.
    h.key(KeyCode::Down);
    h.key(KeyCode::Right);
    assert_eq!(h.bar(), ITEM_HINT);
    h.key(KeyCode::PageDown);
    assert_eq!(h.bar(), BLOCK_HINT);
    assert_eq!(h.framed(), "tail", "everything else fits on the page");
}

#[test]
fn less_h_and_esc_leave_item_mode_but_stay_in_the_view() {
    let mut h = Harness::on(MIX);
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Down);
    let list = "[ ] one\n[ ] two\n^^^ why two";
    h.ch('>');
    h.ch('<');
    assert_eq!(h.framed(), list);
    assert_eq!(h.bar(), BLOCK_HINT);
    h.key(KeyCode::Right);
    assert_eq!(h.framed(), "[ ] one");
    h.ch('h');
    assert_eq!(h.framed(), list);
    // Esc leaves the list first; it does not leave the view yet.
    h.key(KeyCode::Right);
    h.key(KeyCode::Esc);
    assert_eq!(h.framed(), list);
    assert_eq!(h.bar(), BLOCK_HINT);
    // The next Esc leaves the view for the files; only after that does Esc
    // ask whether to quit.
    h.key(KeyCode::Esc);
    assert_eq!(h.bar(), FILES_HINT);
    h.key(KeyCode::Esc);
    assert!(h.shows_box("quit"));
    assert!(!h.quit());
}

#[test]
fn greater_than_on_a_block_that_is_no_list_refuses() {
    let mut h = Harness::on(MIX);
    h.key(KeyCode::Right);
    h.ch('>');
    assert_eq!(h.bar(), bar("> picks items of a list block", BLOCK_HINT));
    assert_eq!(h.framed(), "Current Task Context: x", "still in block mode");
}

#[test]
fn compose_on_a_block_writes_a_remark_below_it() {
    let mut h = Harness::on("# Current Task Context: x\n\na paragraph\n");
    // `c` from the files pane moves to the view and opens the composer on
    // the block under the cursor, quoting its first line as written.
    h.ch('c');
    assert!(h.shows_box("comment"));
    assert_eq!(h.typed(), "");
    assert_eq!(
        h.bar(),
        "work · Tab: mail · Enter add · Esc keeps the draft"
    );
    let screen = h.screen();
    assert!(screen.contains("│ # Current Task Context: x"), "{screen}");
    assert!(
        screen.contains("Enter adds ^^^ · Esc keeps draft"),
        "{screen}"
    );
    h.type_text("check this");
    assert_eq!(h.typed(), "check this");
    // Enter writes the remark under the block, between blank lines.
    h.key(KeyCode::Enter);
    assert_eq!(
        h.read("specs/ctx.md"),
        "# Current Task Context: x\n\n^^^ check this\n\na paragraph\n"
    );
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("remark added: check this", BLOCK_HINT));
    // The view shows the new remark, and the cursor keeps its block.
    assert!(h.screen().contains("^^^ check this"));
    assert_eq!(h.framed(), "Current Task Context: x");
}

#[test]
fn compose_on_an_item_writes_under_the_item() {
    let mut h = Harness::on("- one\n- two\n\ntail\n");
    h.key(KeyCode::Right);
    h.ch('>');
    h.key(KeyCode::Down);
    h.ch('c');
    assert!(h.shows_box("comment on item"));
    assert!(h.screen().contains("│ two"));
    h.type_text("q");
    h.key(KeyCode::Enter);
    // Right under the item, indented to its text: the list stays tight.
    assert_eq!(h.read("specs/ctx.md"), "- one\n- two\n  ^^^ q\n\ntail\n");
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("remark added: q", ITEM_HINT));
    assert_eq!(
        h.framed(),
        "- two\n^^^ q",
        "the frame takes the item and its new remark"
    );
}

#[test]
fn enter_on_an_empty_comment_cancels_without_writing() {
    let mut h = Harness::on("para\n");
    h.ch('c');
    h.key(KeyCode::Enter);
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("comment cancelled", BLOCK_HINT));
    assert_eq!(h.read("specs/ctx.md"), "para\n");
}

#[test]
fn esc_keeps_the_draft_and_c_reopens_it_on_the_same_block() {
    let mut h = Harness::on("para one\n\npara two\n");
    h.ch('c');
    h.type_text("check this");
    // Esc closes the composer and writes nothing.
    h.key(KeyCode::Esc);
    assert!(!h.composing());
    assert_eq!(h.read("specs/ctx.md"), "para one\n\npara two\n");
    assert_eq!(
        h.bar(),
        bar("comment kept as draft — c reopens it", BLOCK_HINT)
    );
    // Away and back: `c` on the same block restores the text.
    h.key(KeyCode::Down);
    h.key(KeyCode::Up);
    h.ch('c');
    assert_eq!(h.typed(), "check this");
    h.key(KeyCode::Enter);
    assert_eq!(
        h.read("specs/ctx.md"),
        "para one\n\n^^^ check this\n\npara two\n"
    );
    assert_eq!(h.bar(), bar("remark added: check this", BLOCK_HINT));
    // Enter rewords the saved remark; `c` still adds a distinct new one.
    h.key(KeyCode::Enter);
    assert!(h.shows_box("edit remark"));
    assert_eq!(h.typed(), "check this");
    h.key(KeyCode::Esc);
    h.ch('c');
    assert!(h.shows_box("comment"));
    assert_eq!(h.typed(), "");
}

#[test]
fn a_draft_belongs_to_its_block() {
    let mut h = Harness::on("para one\n\npara two\n");
    h.ch('c');
    h.type_text("check this");
    h.key(KeyCode::Esc);
    // Another block starts empty: the text never turns up under it.
    h.key(KeyCode::Down);
    h.ch('c');
    assert_eq!(h.typed(), "");
}

#[test]
fn enter_and_e_reword_a_remark_in_place() {
    let mut h = Harness::on("para\n\n^^^ old note\n\nnext\n");
    // Enter on the block edits the remark under it, and quotes the block.
    h.key(KeyCode::Right);
    h.key(KeyCode::Enter);
    assert!(h.shows_box("edit remark"));
    assert_eq!(h.typed(), "old note");
    assert_eq!(
        h.bar(),
        "work · Tab: mail · Enter save · Esc keeps the draft"
    );
    let screen = h.screen();
    assert!(screen.contains("│ para"), "{screen}");
    assert!(screen.contains("Enter saves · Esc keeps draft"), "{screen}");
    h.type_text(" plus");
    h.key(KeyCode::Enter);
    assert_eq!(
        h.read("specs/ctx.md"),
        "para\n\n^^^ old note plus\n\nnext\n"
    );
    assert_eq!(h.bar(), bar("remark updated: old note plus", BLOCK_HINT));
    // On the remark block itself, `e` edits it too.
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "^^^ old note plus");
    h.ch('e');
    assert!(h.shows_box("edit remark"));
    assert!(h.screen().contains("│ para"));
    assert_eq!(h.typed(), "old note plus");
}

#[test]
fn e_in_item_mode_edits_the_items_remark() {
    let mut h = Harness::on("- one\n  ^^^ item note\n- two\n\ntail\n");
    h.key(KeyCode::Right);
    h.ch('>');
    h.ch('e');
    assert!(h.shows_box("edit remark"));
    assert!(h.screen().contains("│ one"));
    assert_eq!(h.typed(), "item note");
    h.type_text("2");
    h.key(KeyCode::Enter);
    assert_eq!(
        h.read("specs/ctx.md"),
        "- one\n  ^^^ item note2\n- two\n\ntail\n"
    );
    assert_eq!(h.bar(), bar("remark updated: item note2", ITEM_HINT));
    // Off the items, Enter/`e` composes on the list itself; delete still
    // points at item mode because only items own these remarks.
    h.ch('<');
    h.ch('e');
    assert!(h.shows_box("comment"));
    assert_eq!(h.typed(), "");
    h.key(KeyCode::Esc);
    h.ch('d');
    assert!(!h.shows_box("delete remark"));
    assert_eq!(
        h.bar(),
        bar("pick an item with → to delete its remark", BLOCK_HINT)
    );
    // A block without a remark: Enter starts a new remark, just like `c`.
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "tail");
    h.key(KeyCode::Enter);
    assert!(h.shows_box("comment"));
    assert_eq!(h.typed(), "");
}

#[test]
fn d_asks_before_deleting_and_only_y_deletes() {
    let original = "- one\n  ^^^ first\n  ^^^ second\n- two\n";
    let mut h = Harness::on(original);
    h.key(KeyCode::Right);
    h.ch('>');
    h.ch('d');
    // The box names the item's last remark and its keys.
    assert!(h.shows_box("delete remark"));
    assert!(h.has_line("Delete \"^^^ second\"?"));
    assert!(h.has_line("y yes   n no   esc cancel"));
    assert_eq!(
        h.bar(),
        bar("delete \"^^^ second\"?", "y delete · n or Esc keeps it")
    );
    // While it is open only `y`, `n` and Esc count: `j` moves nothing.
    h.ch('j');
    assert!(h.shows_box("delete remark"));
    assert_eq!(h.framed(), "- one\n^^^ first\n^^^ second");
    assert_eq!(h.read("specs/ctx.md"), original);
    // `n` keeps the remark, and so does Esc.
    h.ch('n');
    assert!(!h.shows_box("delete remark"));
    assert_eq!(h.bar(), bar("kept", ITEM_HINT));
    h.ch('d');
    h.key(KeyCode::Esc);
    assert!(!h.shows_box("delete remark"));
    assert_eq!(h.bar(), bar("kept", ITEM_HINT));
    assert_eq!(h.read("specs/ctx.md"), original);
    // `y` deletes the last remark; again clears the next one.
    h.ch('d');
    h.ch('y');
    assert_eq!(h.read("specs/ctx.md"), "- one\n  ^^^ first\n- two\n");
    assert_eq!(h.bar(), bar("remark deleted", ITEM_HINT));
    assert!(!h.screen().contains("^^^ second"), "gone from the view too");
    assert_eq!(h.framed(), "- one\n^^^ first");
    h.ch('d');
    h.ch('y');
    assert_eq!(h.read("specs/ctx.md"), "- one\n- two\n");
    h.ch('d');
    assert!(!h.shows_box("delete remark"));
    assert_eq!(h.bar(), bar("no ^^^ remark here to delete", ITEM_HINT));
}

#[test]
fn confirm_delete_off_deletes_at_once() {
    let mut h = Harness::start(Project::new(&[
        ("specdev.toml", "[tui]\nconfirm_delete = false\n"),
        ("specs/ctx.md", "para\n\n^^^ gone\n\nnext\n"),
    ]));
    h.key(KeyCode::Right);
    h.ch('d');
    // No box: the block's remark is gone, and one blank line stays.
    assert!(!h.shows_box("delete remark"));
    assert_eq!(h.read("specs/ctx.md"), "para\n\nnext\n");
    assert_eq!(h.bar(), bar("remark deleted", BLOCK_HINT));
}

#[test]
fn d_refuses_an_answered_remark_and_says_when_there_is_none() {
    let original = "para\n\n^^^ asked\n&&& answered\n\nnext\n";
    let mut h = Harness::on(original);
    h.key(KeyCode::Right);
    h.ch('d');
    assert!(!h.shows_box("delete remark"));
    assert_eq!(
        h.bar(),
        bar(
            "answered remarks stay; add a follow-up, or let the agent compress the dialogue",
            BLOCK_HINT
        )
    );
    assert_eq!(h.read("specs/ctx.md"), original);
    // A block without a remark says so.
    for _ in 0..3 {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.framed(), "next");
    h.ch('d');
    assert!(!h.shows_box("delete remark"));
    assert_eq!(h.bar(), bar("no ^^^ remark here to delete", BLOCK_HINT));
}

#[test]
fn c_adds_a_remark_while_enter_rewords_the_open_one() {
    let mut h = Harness::on("para\n\n^^^ open note\n\nnext\n");
    h.ch('c');
    // `c` always adds; it does not silently turn into an edit.
    assert!(h.shows_box("comment"));
    assert!(h.screen().contains("│ para"));
    assert_eq!(h.typed(), "");
    h.key(KeyCode::Esc);
    h.key(KeyCode::Enter);
    assert!(h.shows_box("edit remark"));
    assert_eq!(h.typed(), "open note");
    h.key(KeyCode::Esc);
    // Once answered, Enter and its `e` alias add a follow-up instead.
    let mut h = Harness::on("para\n\n^^^ asked\n&&& answered\n\nnext\n");
    h.key(KeyCode::Right);
    h.key(KeyCode::Enter);
    assert!(h.shows_box("comment"));
    assert_eq!(h.typed(), "");
    h.key(KeyCode::Esc);
    h.ch('e');
    assert!(h.shows_box("comment"));
    assert_eq!(h.typed(), "");
}

#[test]
fn enter_on_an_answer_follows_up_after_it() {
    let original = "para\n\n^^^ asked\n\n&&& answered\n\nnext\n";
    let mut h = Harness::on(original);
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "&&& answered");
    // The answer belongs to the paragraph above it: the composer opens on
    // that paragraph, for a new remark, since the last one is answered.
    h.key(KeyCode::Enter);
    assert!(h.shows_box("comment"));
    assert!(h.screen().contains("│ para"));
    assert_eq!(h.typed(), "");
    assert_eq!(
        h.bar(),
        "work · Tab: mail · Enter add · Esc keeps the draft"
    );
    h.type_text("follow-up");
    h.key(KeyCode::Enter);
    // Below the answer, the last line of the dialogue.
    assert_eq!(
        h.read("specs/ctx.md"),
        "para\n\n^^^ asked\n\n&&& answered\n\n^^^ follow-up\n\nnext\n"
    );
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("remark added: follow-up", BLOCK_HINT));
    assert_eq!(h.framed(), "&&& answered", "the cursor keeps its block");
    // Enter on the answer again: the follow-up is the paragraph's open
    // remark now, so it rewords that one, as Enter on the paragraph does.
    h.key(KeyCode::Enter);
    assert!(h.shows_box("edit remark"));
    assert_eq!(h.typed(), "follow-up");
    h.key(KeyCode::Esc);
}

#[test]
fn c_on_the_paragraph_follows_up_after_the_answer_too() {
    let original = "para\n\n^^^ asked\n\n&&& answered\n\nnext\n";
    let followed =
        "para\n\n^^^ asked\n\n&&& answered\n\n^^^ and one more\n\nnext\n";
    let mut h = Harness::on(original);
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Down);
    // `c` on the answer opens the composer like Enter does.
    h.ch('c');
    assert!(h.shows_box("comment"));
    h.type_text("and one more");
    h.key(KeyCode::Esc);
    assert_eq!(h.read("specs/ctx.md"), original);
    // The draft belongs to the paragraph, whichever of the two kept it:
    // `c` on the paragraph reopens it.
    h.key(KeyCode::Up);
    h.key(KeyCode::Up);
    assert_eq!(h.framed(), "para");
    h.ch('c');
    assert!(h.shows_box("comment"));
    assert_eq!(h.typed(), "and one more");
    // Submitted from the paragraph, the follow-up still lands below the
    // answer, not between the paragraph and its first remark.
    h.key(KeyCode::Enter);
    assert_eq!(h.read("specs/ctx.md"), followed);
    assert_eq!(h.bar(), bar("remark added: and one more", BLOCK_HINT));
    assert_eq!(h.framed(), "para", "the cursor keeps its block");
    assert!(h.screen().contains("^^^ and one more"));
}

#[test]
fn enter_on_an_answered_remark_follows_up_after_the_answer() {
    let mut h = Harness::on("para\n\n^^^ asked\n&&& answered\n\nnext\n");
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "^^^ asked");
    // A remark is part of its paragraph's dialogue too: once answered,
    // Enter on it adds a follow-up below the answer, instead of reopening
    // the answered question.
    h.key(KeyCode::Enter);
    assert!(h.shows_box("comment"));
    assert!(h.screen().contains("│ para"));
    assert_eq!(h.typed(), "");
    h.type_text("thanks");
    h.key(KeyCode::Enter);
    assert_eq!(
        h.read("specs/ctx.md"),
        "para\n\n^^^ asked\n&&& answered\n\n^^^ thanks\n\nnext\n"
    );
    assert_eq!(h.framed(), "^^^ asked", "the cursor keeps its block");
    // Unanswered, a remark is its paragraph's open one: Enter on it rewords
    // that remark.
    h.key(KeyCode::Down);
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "^^^ thanks");
    h.key(KeyCode::Enter);
    assert!(h.shows_box("edit remark"));
    assert_eq!(h.typed(), "thanks");
    h.type_text(" a lot");
    h.key(KeyCode::Enter);
    assert_eq!(
        h.read("specs/ctx.md"),
        "para\n\n^^^ asked\n&&& answered\n\n^^^ thanks a lot\n\nnext\n"
    );
    assert_eq!(h.bar(), bar("remark updated: thanks a lot", BLOCK_HINT));
}

#[test]
fn c_on_an_answered_item_follows_up_under_it() {
    let mut h = Harness::on("- one\n  ^^^ asked\n  &&& answered\n- two\n");
    h.key(KeyCode::Right);
    h.ch('>');
    h.ch('c');
    // An item's dialogue is part of its own lines: the follow-up goes under
    // the answer, and the list stays tight.
    assert!(h.shows_box("comment on item"));
    assert_eq!(h.typed(), "");
    h.type_text("ok");
    h.key(KeyCode::Enter);
    assert_eq!(
        h.read("specs/ctx.md"),
        "- one\n  ^^^ asked\n  &&& answered\n  ^^^ ok\n- two\n"
    );
    assert_eq!(h.bar(), bar("remark added: ok", ITEM_HINT));
}

#[test]
fn help_opens_on_question_and_any_key_closes_it() {
    let mut h = Harness::on(MIX);
    h.ch('?');
    let screen = h.screen();
    for line in [
        "specdev tui",
        "  Tab        switch work / mail screen (Shift-Tab too)",
        "  b          hide / show the files pane (view gets the width)",
        "  ↑↓ or j/k  move (files: entry, view: block or item)",
        "  PgUp/PgDn  page the files or the view",
        "  → or l     files → view → list items (> also steps in)",
        "  ← or h     list items → view → files (< also steps out)",
        "  Enter/→    folder or done row: open or close it (space too)",
        "  ← or h     closes an open fold row · a file goes up to its folder",
        "  [ / ]      previous / next group (tracks / tasks / specs)",
        "  Enter/g    focus view (files) · Enter acts on the view thread",
        "  Enter/e    reword an open ^^^ · follow up after &&& · add if none",
        "  c          add a new ^^^ to the block or item",
        "  d          delete the newest unanswered ^^^ (confirms)",
        "  space      stored task: tick / untick a checkbox",
        "  a          stored draft: approve it (confirms)",
        "  r / s      jump to tracks / specs",
        "  Esc        keep draft · leave list · back to files · quit",
        "  q          quit: asks y / n (Ctrl-C quits at once)",
        "  moving the files cursor previews the file at once;",
        "  comment drafts survive Esc and reopen on the same target.",
        "any key closes this help",
    ] {
        assert!(screen.contains(line), "`{line}` missing");
    }
    assert!(!screen.contains("m          stored task"), "{screen}");
    // Any key closes it, and does only that.
    h.ch('j');
    assert!(!h.shows_box("help"));
    assert_eq!(h.pointed(), "ctx");
    assert_eq!(h.bar(), FILES_HINT);
    h.ch('?');
    h.ch('c');
    assert!(!h.composing());
    h.ch('?');
    h.key(KeyCode::Esc);
    assert!(!h.quit());
    assert!(!h.shows_box("quit"));
    assert_eq!(h.bar(), FILES_HINT);
}

#[test]
fn q_and_esc_ask_before_quitting() {
    let mut h = Harness::on("para\n");
    h.ch('q');
    assert!(!h.quit());
    assert!(h.shows_box("quit"));
    assert!(h.has_line("Quit specdev tui?"));
    assert!(h.has_line("y yes   n no   esc cancel"));
    // The notice stays in the bar behind the box's own hint.
    assert_eq!(h.bar(), bar("quit? y / n", "y quit · n or Esc stays"));
    // While it is open only `y`, `n` and Esc count.
    h.ch('j');
    assert!(h.shows_box("quit"));
    h.ch('n');
    assert!(!h.quit());
    assert_eq!(h.bar(), bar("staying", FILES_HINT));
    // Esc on the files pane asks the same, and Esc again stays.
    h.key(KeyCode::Esc);
    assert!(h.shows_box("quit"));
    h.key(KeyCode::Esc);
    assert!(!h.quit());
    assert_eq!(h.bar(), bar("staying", FILES_HINT));
    // `y` quits.
    h.ch('q');
    h.ch('y');
    assert!(h.quit());
    // Ctrl-C quits at once, even with the box open.
    let mut h = Harness::on("para\n");
    h.ch('q');
    h.ctrl('c');
    assert!(h.quit());
    // `[tui] confirm_quit = false` quits without asking.
    let mut h = Harness::start(Project::new(&[
        ("specdev.toml", "[tui]\nconfirm_quit = false\n"),
        ("specs/ctx.md", "para\n"),
    ]));
    h.ch('q');
    assert!(h.quit());
}

#[test]
fn read_only_targets_refuse_with_a_notice_and_stay_unwritten() {
    let content = "---\nkey: value\n---\n# Example\n\npara\n";
    let mut h = Harness::start(Project::new(&[("specs/example.md", content)]));
    // Frontmatter is specdev-owned.
    h.ch('c');
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("frontmatter is specdev-owned", BLOCK_HINT));
    assert_eq!(h.read("specs/example.md"), content);

    // Code blocks are skipped by scan, so remarks in them would be lost.
    let mut h = Harness::on(MIX);
    h.key(KeyCode::Right);
    for _ in 0..3 {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.framed(), "```rust\nlet a = 1;\n```");
    h.ch('c');
    assert!(!h.composing());
    assert_eq!(
        h.bar(),
        bar("remarks inside code blocks are ignored by scan", BLOCK_HINT)
    );

    // An answer has no remark of its own to edit: Enter/`e` follows up on
    // the block above instead.
    let mut h = Harness::on("para\n\n^^^ note\n\n&&& answer\n\nnext\n");
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "&&& answer");
    h.ch('e');
    assert!(h.shows_box("comment"));
    assert!(h.screen().contains("│ para"));
    assert_eq!(h.typed(), "");

    // A marker with no block above it has nothing to attach to, and one
    // under a block that can't carry remarks goes by that block's rule.
    let mut h = Harness::on("^^^ note\n\n&&& answer\n\npara\n");
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "&&& answer");
    h.ch('c');
    assert!(!h.composing());
    assert_eq!(
        h.bar(),
        bar("remarks attach to content, not to markers", BLOCK_HINT)
    );
    let under_code =
        "```rust\nlet a = 1;\n```\n\n^^^ asked\n\n&&& answered\n\nnext\n";
    let mut h = Harness::on(under_code);
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "&&& answered");
    h.ch('c');
    assert!(!h.composing());
    assert_eq!(
        h.bar(),
        bar("remarks inside code blocks are ignored by scan", BLOCK_HINT)
    );
    assert_eq!(h.read("specs/ctx.md"), under_code);

    // A track's checkpoints are specdev's.
    let mut h = Harness::start(grouped());
    h.key(KeyCode::Right);
    for _ in 0..4 {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.framed(), "- 2026-11-20 — opened");
    h.ch('c');
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("specdev-written section", BLOCK_HINT));
}

#[test]
fn the_files_pane_has_a_fixed_width_and_b_hides_and_shows_it() {
    let mut h = Harness::on(MIX);
    let top = h.rows()[0].clone();
    // Default `[tui] files_width = 32`: files pane cols 0..31, view from 32.
    assert_eq!(top.chars().position(|c| c == '┓'), Some(31), "{top:?}");
    assert_eq!(top.chars().position(|c| c == '┌'), Some(32), "{top:?}");
    // `b` hides the pane and moves the focus to the view, full width.
    h.ch('b');
    let top = h.rows()[0].clone();
    assert_eq!(
        top.chars().position(|c| c == '┓'),
        Some(usize::from(WIDTH - 1)),
        "{top:?}"
    );
    assert_eq!(h.bar(), BLOCK_HINT, "the focus moved to the view");
    // `b` again brings the pane back without taking the focus.
    h.ch('b');
    let top = h.rows()[0].clone();
    assert_eq!(top.chars().position(|c| c == '┐'), Some(31), "{top:?}");
    assert_eq!(top.chars().position(|c| c == '┏'), Some(32), "{top:?}");
    assert_eq!(h.bar(), BLOCK_HINT);
    // A focus request from the view shows a hidden pane again.
    h.ch('b');
    h.ch('s');
    assert_eq!(h.bar(), FILES_HINT);
    let top = h.rows()[0].clone();
    assert_eq!(top.chars().position(|c| c == '┓'), Some(31), "{top:?}");
}

#[test]
fn the_view_shows_the_gutter_unless_disabled_or_narrow() {
    let mut h = Harness::on(MIX);
    let rows = h.rows();
    let row = rows.iter().find(|r| r.contains("para one")).unwrap();
    // Files 32 columns + the view's left border; two digit columns and a
    // space of gutter before the block.
    let gutter: String = row.chars().skip(33).take(3).collect();
    assert_eq!(gutter, " 3 ", "{row:?}");

    // `[tui] gutter = false` removes it; `files_width` sets the pane width.
    let mut h = Harness::start(Project::new(&[
        ("specdev.toml", "[tui]\nfiles_width = 44\ngutter = false\n"),
        ("specs/ctx.md", MIX),
    ]));
    let top = h.rows()[0].clone();
    assert_eq!(top.chars().position(|c| c == '┓'), Some(43), "{top:?}");
    let rows = h.rows();
    let row = rows.iter().find(|r| r.contains("para one")).unwrap();
    // View inner starts at column 44; no line number sits there.
    let before: String = row.chars().skip(45).take(3).collect();
    assert_ne!(before, " 3 ", "{row:?}");
}

fn mail_message(
    id: &str,
    thread: &str,
    from: &str,
    to: &str,
    kind: MessageKind,
    body: &str,
    created: i64,
) -> Message {
    Message {
        id: id.into(),
        project: "alpha".into(),
        thread: thread.into(),
        from: from.into(),
        to: to.into(),
        kind,
        body: body.into(),
        reply_to: None,
        created,
    }
}

fn mail_detail(
    id: &str,
    subject: &str,
    participants: &[&str],
    status: ThreadStatus,
    updated: i64,
    messages: Vec<Message>,
) -> ThreadDetail {
    ThreadDetail {
        thread: Thread {
            id: id.into(),
            project: "alpha".into(),
            subject: subject.into(),
            task: None,
            participants: participants.iter().map(|p| p.to_string()).collect(),
            status,
            created_by: "orch".into(),
            created: updated - 100,
            updated,
        },
        messages,
    }
}

fn mail_summary(detail: &ThreadDetail) -> ThreadSummary {
    ThreadSummary {
        id: detail.thread.id.clone(),
        subject: detail.thread.subject.clone(),
        participants: detail.thread.participants.clone(),
        count: detail.messages.len(),
        updated: detail.thread.updated,
        status: detail.thread.status,
    }
}

fn mail_fixture() -> (Vec<ThreadSummary>, Vec<ThreadDetail>) {
    let newest = mail_detail(
        "tbbbbb",
        "nbx4 done",
        &["orch", "worker-2"],
        ThreadStatus::Open,
        200,
        vec![mail_message(
            "mbbbbb",
            "tbbbbb",
            "orch",
            "worker-2",
            MessageKind::Prompt,
            "Ship it.",
            150,
        )],
    );
    let older = mail_detail(
        "taaaaa",
        "qnon fix",
        &["orch", "worker-1"],
        ThreadStatus::Open,
        100,
        vec![mail_message(
            "maaaaa",
            "taaaaa",
            "worker-1",
            "orch",
            MessageKind::Report,
            "## Done\n\nFixed the parser.",
            100,
        )],
    );
    let closed = mail_detail(
        "tccccc",
        "closed one",
        &["orch", "worker-2"],
        ThreadStatus::Closed,
        50,
        vec![mail_message(
            "mccccc",
            "tccccc",
            "worker-2",
            "orch",
            MessageKind::Report,
            "Closed already.",
            50,
        )],
    );
    let details = vec![older.clone(), newest.clone(), closed.clone()];
    let summaries = details.iter().map(mail_summary).collect();
    (summaries, details)
}

fn mail_project() -> (Project, Browser, MemoryStore) {
    let project = Project::new(&[
        ("specs/ctx.md", "one\n\ntwo\n"),
        ("specs/overview.md", "three\n"),
    ]);
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let (threads, details) = mail_fixture();
    store.set_mail(threads, details);
    (project, browser, store)
}

#[test]
fn tab_switches_screens_and_keeps_each_screens_cursor() {
    let (project, browser, store) = mail_project();
    let mut h = Harness::start_with_store(project, browser, store);
    h.settle_store();
    // Work screen: select ctx, move into the view and down one block.
    h.ch('s');
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "two");
    assert!(h.bar().starts_with(WORK_PREFIX), "{}", h.bar());

    // Tab: the mail screen, newest thread first, its detail on the right.
    h.key(KeyCode::Tab);
    assert!(h.bar().starts_with("mail · Tab: work · "), "{}", h.bar());
    let screen = h.screen();
    assert!(screen.contains("┏ mail"), "{screen}");
    assert!(screen.contains("worker-2  nbx4 done"), "{screen}");
    assert!(screen.contains("▸ closed  1"), "{screen}");
    assert!(screen.contains("orch · prompt ·"), "{screen}");
    h.settle_store();
    // Move the mail cursor to the older thread.
    h.key(KeyCode::Down);
    h.settle_store();
    assert!(
        h.pointed().ends_with("worker-1  qnon fix"),
        "{}",
        h.pointed()
    );
    assert!(h.screen().contains("worker-1 · report ·"));

    // Back to work: the view cursor is still on the second block.
    h.key(KeyCode::Tab);
    assert!(h.bar().starts_with(WORK_PREFIX), "{}", h.bar());
    assert_eq!(h.framed(), "two");
    h.key(KeyCode::Left);
    assert_eq!(h.pointed(), "ctx");
    // Shift-Tab goes to mail too, and its cursor is still on the older thread.
    h.key(KeyCode::BackTab);
    assert!(h.bar().starts_with("mail · Tab: work · "), "{}", h.bar());
    assert!(
        h.pointed().ends_with("worker-1  qnon fix"),
        "{}",
        h.pointed()
    );
    // And back again to the work screen.
    h.key(KeyCode::BackTab);
    assert_eq!(h.bar(), FILES_HINT);
}

#[test]
fn tab_keeps_its_meaning_inside_the_composer() {
    let mut h = Harness::on("para\n");
    h.ch('c');
    h.type_text("a");
    h.key(KeyCode::Tab);
    assert!(h.composing(), "Tab stayed in the composer");
    assert!(!h.screen().contains("┏ mail"), "the screen did not switch");
    assert!(h.bar().starts_with(WORK_PREFIX), "{}", h.bar());
    h.type_text("b");
    h.key(KeyCode::Enter);
    let text = h.read("specs/ctx.md");
    assert!(text.starts_with("para\n\n^^^ a"), "{text}");
    assert!(text.contains('b'), "{text}");
}

#[test]
fn a_new_report_and_question_show_a_notice_on_either_screen() {
    let (project, browser, store) = mail_project();
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.settle_store();
    assert!(!h.bar().contains("mail:"), "{}", h.bar());

    let mut detail = mail_fixture()
        .1
        .into_iter()
        .find(|detail| detail.thread.id == "tbbbbb")
        .unwrap();
    detail.messages.push(mail_message(
        "mbbbb2",
        "tbbbbb",
        "worker-2",
        "orch",
        MessageKind::Report,
        "nbx4 done",
        300,
    ));
    detail.thread.updated = 300;
    store.add_mail_message(&detail);
    h.model.force_mail_poll();
    h.settle_store();
    assert!(
        h.bar().contains("mail: report from worker-2: nbx4 done"),
        "{}",
        h.bar()
    );
    // The notice is still there on the mail screen.
    h.key(KeyCode::Tab);
    assert!(
        h.bar().contains("mail: report from worker-2: nbx4 done"),
        "{}",
        h.bar()
    );
    assert!(h.screen().contains("nbx4 done"), "{}", h.screen());
    assert!(h.screen().contains("worker-2 · report ·"));

    detail.messages.push(mail_message(
        "mbbbb3",
        "tbbbbb",
        "worker-2",
        "orch",
        MessageKind::Question,
        "Need a decision.",
        400,
    ));
    detail.thread.updated = 400;
    store.add_mail_message(&detail);
    h.model.force_mail_poll();
    h.settle_store();
    assert!(
        h.bar().contains("mail: question from worker-2: nbx4 done"),
        "{}",
        h.bar()
    );
}

#[test]
fn mail_screen_shows_the_stats_line() {
    let (project, browser, store) = mail_project();
    let mut h = Harness::start_with_store(project, browser, store);
    h.settle_store();
    h.key(KeyCode::Tab);
    let top = h.rows().into_iter().next().unwrap();
    assert!(
        top.contains("3 threads · 2 open · 1 closed · 3 messages · last "),
        "{top:?}"
    );
    assert!(top.ends_with(" ago"), "{top:?}");
}

#[test]
fn mail_screen_says_no_mail_yet_when_there_are_no_threads() {
    let project = Project::new(&[("specs/ctx.md", "one\n")]);
    let browser = online_browser(&project, stored_task());
    let store = MemoryStore::new(stored_task());
    let mut h = Harness::start_with_store(project, browser, store);
    h.settle_store();
    h.key(KeyCode::Tab);
    let screen = h.screen();
    assert!(h.screen().contains("no mail yet"), "{screen}");
}

#[test]
fn mail_screen_shows_plain_errors_on_the_screen_and_as_a_notice() {
    for (raw, expected) in [
        (
            "specdev-server: missing specdev-agent header; call the server through the specdev CLI with --as <name> or SPECDEV_AGENT (bad_request)",
            "mail: server refused: missing specdev-agent header",
        ),
        ("server unavailable", "mail: server is unreachable"),
        (
            "specdev-server: no such route; the CLI and specdev-server versions may not match (not_found)",
            "mail: server is too old (no such route)",
        ),
    ] {
        let (project, browser, store) = mail_project();
        let mut h = Harness::start_with_store(project, browser, store.clone());
        h.settle_store();
        store.set_error(Some(raw));
        h.model.force_mail_poll();
        h.settle_store();
        h.key(KeyCode::Tab);
        let screen = h.screen();
        assert!(screen.contains(expected), "{raw}: {screen}");
        assert!(h.bar().contains(expected), "{raw}: {}", h.bar());
        assert!(screen.contains("mail (stale)"), "{raw}: {screen}");
    }
}

#[test]
fn mail_screen_shows_stale_when_the_store_is_down() {
    let (project, browser, store) = mail_project();
    let mut h = Harness::start_with_store(project, browser, store.clone());
    h.settle_store();
    h.key(KeyCode::Tab);
    assert!(h.screen().contains("┏ mail "), "{}", h.screen());
    assert!(!h.bar().contains("stale"), "{}", h.bar());
    assert!(h.screen().contains("nbx4 done"));

    store.set_fail(true);
    h.model.force_mail_poll();
    h.settle_store();
    let screen = h.screen();
    assert!(screen.contains("mail (stale)"), "{screen}");
    assert!(h.bar().contains("mail · Tab: work"), "{}", h.bar());
    assert!(h.bar().contains("stale"), "{}", h.bar());
    assert!(
        screen.contains("nbx4 done"),
        "the last threads stay: {screen}"
    );
}

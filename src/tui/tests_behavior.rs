//! Behavior tests for `specdev tui`: key sequences in, screen text and file
//! contents out. They drive the app only through `Harness`, so they survive
//! the tui-realm refactor (task 0048) unchanged; only `Harness` is rewired.

use std::cell::Cell;
use std::fs;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use specdev_api::task::{Kind, Priority, Risk, Stage, Status, Task, TaskList};

use super::app::{Model, to_event};
use super::browser::Browser;
use crate::issue::cache::{Cache, TaskClient};

/// The notice bar's hints, one per focus: what the operator reads to know
/// where the cursor is.
const FILES_HINT: &str = "↑↓ file · PgUp/PgDn page · → view · [ ] group · r/t/s · d done · q quit · ? help";
const BLOCK_HINT: &str = "↑↓ block · PgUp/PgDn page · → list items · ← files · c comment · e edit · d delete remark · q quit";
const ITEM_HINT: &str = "↑↓ item · c comment item · e edit · d delete remark · ← or Esc leave list · q quit";

/// The terminal the tests draw on: wide enough for every hint behind a
/// notice, tall enough for a page of blocks and the whole composer.
const WIDTH: u16 = 200;
const HEIGHT: u16 = 30;

/// Rows visible in each pane: the screen minus the notice bar and the
/// pane's own borders. PageUp/PageDown move by this many rows.
const ROWS: usize = HEIGHT as usize - 3;

/// A spec with one block of each kind: a heading, a paragraph, a list whose
/// second item carries a remark, a code block, and a closing paragraph.
const MIX: &str = "# Current Task Context: x\n\npara one\n\n- [ ] one\n- [ ] two\n  ^^^ why two\n\n```rust\nlet a = 1;\n```\n\ntail\n";

/// A draft task file in the layout `specdev` writes it.
const TASK: &str = "---\nid: 0001-x\nstatus: draft\nscope: []\ncreated: 2026-11-20\n---\n# Task: x\n\n## Plan\n\n- [ ] one\n\nSome paragraph.\n\n## Log\n\n- 2026-11-20 created: x\n";

/// An archived task.
const ARCHIVED: &str = "---\nid: 0000-old\nstatus: done\nscope: []\ncreated: 2026-11-19\n---\n# Task: old\n\n## Log\n\n- 2026-11-19 created: old\n";

/// The task-list call, in memory: issue behavior tests never open a socket.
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

/// A scratch project in a temp dir: `specs/` with `tasks/` (and its `done/`
/// archive) and `tracks/`, holding the files a test hands in.
struct Project {
    dir: tempfile::TempDir,
}

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for sub in ["specs/tasks/done", "specs/tracks"] {
            fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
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
        project: "0123456789abcdef".into(),
        title: "Show stored tasks".into(),
        kind: Kind::Feature,
        status: Status::InProgress,
        stage: Some(Stage::Implement),
        priority: Priority::P1,
        risk: Risk::NeedsApproval,
        labels: vec!["api".into(), "task-store".into()],
        assignee: Some("worker-2".into()),
        parent: None,
        source: None,
        scope: vec!["src/tui".into()],
        goal: "List cached work.".into(),
        plan: "Render the task fields.".into(),
        acceptance: "The issue opens read-only.".into(),
        review: "Pending operator review.".into(),
        summary: "Shipped in the TUI.".into(),
        created: 1,
        updated: 2,
        version: 3,
    }
}

/// Write a snapshot through the fake client, then load it as a stale cache, as
/// a restart of the TUI would.
fn cached_browser(project: &Project) -> Browser {
    let dir = project.dir.path().join("cache");
    let api_project = crate::calllog::project(project.dir.path());
    let mut cache = Cache::load_from(api_project.clone(), &dir);
    cache
        .refresh(&FakeClient::new(Ok(TaskList {
            tasks: vec![stored_task()],
        })))
        .unwrap();
    Browser::with_cache(project.dir.path(), Cache::load_from(api_project, &dir))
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

    fn cached(project: Project) -> Self {
        let browser = cached_browser(&project);
        Self::start_with_browser(project, browser)
    }

    fn refresh_issues(&mut self, client: &impl TaskClient) -> bool {
        self.model.refresh_issues_with(client)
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
        self.rows()
            .iter()
            .any(|row| row.split(BORDERS).any(|part| part.trim() == line))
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

/// One file per browser group: a track, an open task, a spec, and an
/// archived task.
fn grouped() -> Project {
    Project::new(&[
        (
            "specs/tracks/alpha.md",
            "# Track: alpha\n\n## Goal\n\nShip it.\n\n## Checkpoints\n\n- 2026-11-20 — opened\n",
        ),
        ("specs/tasks/0001-x.md", TASK),
        ("specs/ctx.md", MIX),
        ("specs/tasks/done/0000-old.md", ARCHIVED),
    ])
}

/// What the notice bar shows: the notice, then the hint behind it.
fn bar(notice: &str, hint: &str) -> String {
    format!("{notice}  — {hint}")
}

#[test]
fn opens_on_the_first_file_with_it_previewed_and_the_files_focused() {
    let mut h = Harness::start(Project::new(&[
        ("specs/ctx.md", "# Current Task Context: x\n\na paragraph\n"),
        ("specs/overview.md", "Overview text\n"),
    ]));
    // No tracks or tasks: the first spec, in file order.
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
fn files_are_grouped_and_the_done_archive_stays_folded_until_d() {
    let mut h = Harness::start(grouped());
    // Tracks first, then the tasks with their status, the specs, and the
    // archive's header.
    let screen = h.screen();
    for text in [
        "── tracks",
        "── tasks",
        "0001-x (draft)",
        "── specs",
        "── done (1) ▸ d",
    ] {
        assert!(screen.contains(text), "`{text}` missing: {screen}");
    }
    assert!(!screen.contains("0000-old"), "folded: {screen}");
    assert_eq!(h.pointed(), "alpha");
    // `d` in the files pane unfolds the archive; the cursor keeps its file.
    h.ch('d');
    let screen = h.screen();
    assert!(screen.contains("── done (1) ▾"), "{screen}");
    assert!(screen.contains("0000-old"), "{screen}");
    assert_eq!(h.pointed(), "alpha");
    // An archived task opens read-only.
    for _ in 0..3 {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.pointed(), "0000-old (done)");
    assert!(h.screen().contains(" — read-only "));
    // Folding again drops its row: the cursor falls back to the file above.
    h.ch('d');
    assert_eq!(h.pointed(), "ctx");
    assert!(!h.screen().contains("0000-old"));
}

#[test]
fn cached_issues_sit_between_tasks_and_specs_without_changing_markdown_groups() {
    let mut h = Harness::cached(grouped());
    let screen = h.screen();
    for text in [
        "── tracks",
        "── tasks",
        "── issues (stale)",
        "k7f3 Show stored tasks (in-progress/implement)",
        "── specs",
        "── done (1) ▸ d",
    ] {
        assert!(screen.contains(text), "`{text}` missing: {screen}");
    }
    let ordered = ["── tracks", "── tasks", "── issues (stale)", "── specs"]
        .map(|text| screen.find(text).unwrap());
    assert!(
        ordered.windows(2).all(|pair| pair[0] < pair[1]),
        "{ordered:?}"
    );

    // The Markdown jump keys and archive fold keep their old targets.
    h.ch('t');
    assert_eq!(h.pointed(), "0001-x (draft)");
    h.ch(']');
    assert_eq!(
        h.pointed(),
        "k7f3 Show stored tasks (in-progress/implement)"
    );
    h.ch(']');
    assert_eq!(h.pointed(), "ctx");
    h.ch('r');
    assert_eq!(h.pointed(), "alpha");
    h.ch('d');
    assert!(h.screen().contains("── done (1) ▾"));
    assert!(h.screen().contains("0000-old"));
}

#[test]
fn a_failed_issue_refresh_keeps_the_rows_and_only_marks_the_group_stale() {
    let mut h = Harness::cached(grouped());
    let good = FakeClient::new(Ok(TaskList {
        tasks: vec![stored_task()],
    }));
    assert!(h.refresh_issues(&good));
    let screen = h.screen();
    assert!(screen.contains("── issues "), "{screen}");
    assert!(!screen.contains("issues (stale)"), "{screen}");

    let down = FakeClient::new(Err("server unavailable".into()));
    assert!(h.refresh_issues(&down));
    assert_eq!(down.calls.get(), 1);
    let screen = h.screen();
    assert!(screen.contains("── issues (stale)"), "{screen}");
    assert!(
        screen.contains("k7f3 Show stored tasks (in-progress/implement)"),
        "{screen}"
    );
    assert_eq!(h.bar(), FILES_HINT, "no error dialog or notice");
    assert!(!h.shows_box("comment"));
    assert!(!h.shows_box("help"));
    assert!(!h.shows_box("quit"));

    // The ordinary reload tick does not hammer a failing server.
    assert!(!h.model.tick_with_client(&down));
    assert_eq!(down.calls.get(), 1);
}

#[test]
fn opening_a_cached_issue_renders_its_fields_and_refuses_remarks() {
    let mut h = Harness::cached(grouped());
    h.ch('t');
    h.ch(']');
    assert_eq!(
        h.pointed(),
        "k7f3 Show stored tasks (in-progress/implement)"
    );
    let screen = h.screen();
    for text in [
        "issue:k7f3",
        "k7f3 Show stored tasks",
        "kind: feature",
        "status: in-progress/implement",
        "priority: p1",
        "risk: needs-approval",
        "labels: api, task-store",
        "assignee: worker-2",
        "version: 3",
        "Goal",
        "List cached work.",
        "Plan",
        "Render the task fields.",
        "Acceptance",
        "The issue opens read-only.",
        "Review",
        "Pending operator review.",
        "Summary",
        "Shipped in the TUI.",
    ] {
        assert!(screen.contains(text), "`{text}` missing: {screen}");
    }

    h.key(KeyCode::Right);
    h.ch('c');
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("stored task is read-only", BLOCK_HINT));
    h.ch('e');
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("no ^^^ remark here to edit", BLOCK_HINT));
    assert!(
        !h.model.tick(),
        "a synthetic issue key is never re-opened as a file"
    );
    assert_eq!(h.read("specs/ctx.md"), MIX);
}

#[test]
fn r_t_s_and_brackets_jump_between_groups_of_files() {
    let mut h = Harness::start(grouped());
    h.ch('t');
    assert_eq!(h.pointed(), "0001-x (draft)");
    h.ch('s');
    assert_eq!(h.pointed(), "ctx");
    h.ch('r');
    assert_eq!(h.pointed(), "alpha");
    // From the view too: the jump lands back in the files pane.
    h.key(KeyCode::Tab);
    assert_eq!(h.bar(), BLOCK_HINT);
    h.ch('t');
    assert_eq!(h.pointed(), "0001-x (draft)");
    assert_eq!(h.bar(), FILES_HINT);
    // `[` and `]` go to the previous and the next group, and stop at the ends.
    h.ch('[');
    assert_eq!(h.pointed(), "alpha");
    h.ch('[');
    assert_eq!(h.pointed(), "alpha");
    h.ch(']');
    assert_eq!(h.pointed(), "0001-x (draft)");
    h.key(KeyCode::Tab);
    h.ch(']');
    assert_eq!(h.pointed(), "ctx");
    assert_eq!(h.bar(), FILES_HINT);
    h.ch(']');
    assert_eq!(
        h.pointed(),
        "ctx",
        "the folded archive is no group to land in"
    );
}

#[test]
fn a_jump_to_an_empty_group_says_so() {
    let mut h = Harness::on("para\n");
    h.ch('r');
    assert_eq!(h.bar(), bar("no tracks files", FILES_HINT));
    assert_eq!(h.pointed(), "ctx", "the cursor keeps its file");
}

#[test]
fn tab_enter_and_the_arrows_switch_between_the_panes() {
    let mut h = Harness::on(MIX);
    // Left in the files pane goes nowhere.
    h.key(KeyCode::Left);
    assert_eq!(h.bar(), FILES_HINT);
    assert_eq!(h.framed(), "", "nothing in the view is framed");
    // →, Tab, Enter and `g` focus the view, on its first block.
    h.key(KeyCode::Right);
    assert_eq!(h.bar(), BLOCK_HINT);
    assert_eq!(h.framed(), "Current Task Context: x");
    h.key(KeyCode::Left);
    assert_eq!(h.bar(), FILES_HINT);
    h.key(KeyCode::Tab);
    assert_eq!(h.bar(), BLOCK_HINT);
    h.key(KeyCode::Tab);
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
    assert_eq!(h.bar(), "Enter add · Esc keeps the draft");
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
    // The draft is spent: `c` now reopens the saved remark for editing.
    h.ch('c');
    assert!(h.shows_box("edit remark"));
    assert_eq!(h.typed(), "check this");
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
fn e_rewords_a_remark_in_place() {
    let mut h = Harness::on("para\n\n^^^ old note\n\nnext\n");
    // `e` on the block edits the remark under it, and quotes the block.
    h.ch('e');
    assert!(h.shows_box("edit remark"));
    assert_eq!(h.typed(), "old note");
    assert_eq!(h.bar(), "Enter save · Esc keeps the draft");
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
    // Off the items, the list itself has no remark to edit or delete: the
    // notice points at item mode.
    h.ch('<');
    h.ch('e');
    assert!(!h.composing());
    assert_eq!(
        h.bar(),
        bar("pick an item with → to edit its remark", BLOCK_HINT)
    );
    h.ch('d');
    assert!(!h.shows_box("delete remark"));
    assert_eq!(
        h.bar(),
        bar("pick an item with → to delete its remark", BLOCK_HINT)
    );
    // A block without any remark says so.
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "tail");
    h.ch('e');
    assert_eq!(h.bar(), bar("no ^^^ remark here to edit", BLOCK_HINT));
}

#[test]
fn a_remark_on_a_task_leaves_frontmatter_and_log_alone() {
    let mut h = Harness::start(Project::new(&[("specs/tasks/0001-x.md", TASK)]));
    assert_eq!(h.pointed(), "0001-x (draft)");
    assert!(h.screen().contains("/specs/tasks/0001-x.md"));
    h.key(KeyCode::Right);
    for _ in 0..4 {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.framed(), "Some paragraph.");
    h.ch('c');
    h.type_text("why");
    h.key(KeyCode::Enter);
    assert_eq!(
        h.read("specs/tasks/0001-x.md"),
        TASK.replace("Some paragraph.\n", "Some paragraph.\n\n^^^ why\n")
    );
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
            "answered remarks stay; edit it, or let the agent compress the dialogue",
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
fn c_on_an_open_remark_reopens_it_instead_of_stacking() {
    let mut h = Harness::on("para\n\n^^^ open note\n\nnext\n");
    h.ch('c');
    // The block has an open remark: `c` edits it instead of adding one.
    assert!(h.shows_box("edit remark"));
    assert!(h.screen().contains("│ para"));
    assert_eq!(h.typed(), "open note");
    h.key(KeyCode::Esc);
    // Once answered, `c` adds a follow-up and `e` still rewords the question.
    let mut h = Harness::on("para\n\n^^^ asked\n&&& answered\n\nnext\n");
    h.ch('c');
    assert!(h.shows_box("comment"));
    assert_eq!(h.typed(), "");
    h.key(KeyCode::Esc);
    h.ch('e');
    assert!(h.shows_box("edit remark"));
    assert_eq!(h.typed(), "asked");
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
    assert_eq!(h.bar(), "Enter add · Esc keeps the draft");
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
        "  Tab        switch files / view pane",
        "  ↑↓ or j/k  move (files: entry, view: block or item)",
        "  PgUp/PgDn  page the files or the view",
        "  → or l     files → view → list items (> also steps in)",
        "  ← or h     list items → view → files (< also steps out)",
        "  [ / ]      previous / next group of files",
        "  Enter/g    focus view (files) · comment (view)",
        "  c          comment (reopens an open remark)",
        "  e          edit the ^^^ remark of the block or item",
        "  d          files: fold done · view: delete a remark",
        "  r / t / s  jump to tracks / tasks / specs",
        "  Esc        keep draft · leave list · back to files · quit",
        "  q          quit: asks y / n (Ctrl-C quits at once)",
        "  moving the files cursor previews the file at once;",
        "  comment drafts survive Esc and reopen on the same target.",
        "any key closes this help",
    ] {
        assert!(screen.contains(line), "`{line}` missing");
    }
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
    let mut h = Harness::start(Project::new(&[("specs/tasks/0001-x.md", TASK)]));
    // The frontmatter is specdev's.
    h.ch('c');
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("frontmatter is specdev-owned", BLOCK_HINT));
    // So is everything from `## Log` down.
    for _ in 0..5 {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.framed(), "Log");
    h.ch('c');
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("specdev-written section", BLOCK_HINT));
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "- 2026-11-20 created: x");
    h.ch('c');
    assert_eq!(h.bar(), bar("specdev-written section", BLOCK_HINT));
    assert_eq!(h.read("specs/tasks/0001-x.md"), TASK);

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

    // An answer has no remark of its own to edit. (Commenting on it follows
    // up on the block above: `enter_on_an_answer_follows_up_after_it`.)
    let mut h = Harness::on("para\n\n^^^ note\n\n&&& answer\n\nnext\n");
    h.key(KeyCode::Right);
    h.key(KeyCode::Down);
    h.key(KeyCode::Down);
    assert_eq!(h.framed(), "&&& answer");
    h.ch('e');
    assert!(!h.composing());
    assert_eq!(h.bar(), bar("no ^^^ remark here to edit", BLOCK_HINT));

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

    // An archived task is read-only through and through.
    let mut h = Harness::start(grouped());
    h.ch('d');
    for _ in 0..3 {
        h.key(KeyCode::Down);
    }
    assert_eq!(h.pointed(), "0000-old (done)");
    h.ch('c');
    assert!(!h.composing());
    assert_eq!(
        h.bar(),
        bar("archived task (done/) is read-only", BLOCK_HINT)
    );
    assert_eq!(h.read("specs/tasks/done/0000-old.md"), ARCHIVED);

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

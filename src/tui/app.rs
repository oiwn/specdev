//! The tui-realm application: component ids, messages, and the model that
//! owns the project data and applies every message (task 0048).
//!
//! Components own their view state and keys and turn events into `Msg`s;
//! `Model::update` moves focus and owns local Markdown writes (under the
//! project lock). Stored-task I/O belongs to `store_worker`, whose results
//! are polled on the tick. Domain data (`Doc`, `Browser`) stays plain Rust
//! and is pushed to components through their typed setters, reached with
//! `Model::component_mut`.
//!
//! The two panes are always mounted and hold the focus between them. A popup
//! (composer, confirm, help, legend, themes, palette, stats) is mounted when it opens and
//! unmounted when it closes, which hands the focus back to the pane it
//! covered; the pane keeps its focused look meanwhile (`AlwaysActive`, set by
//! `draw`). The model never reads a popup's state: a popup reports by message
//! (`Submit`, `Cancel`, `Discard`, `Confirmed`, `CloseHelp`, `CloseLegend`,
//! `KeepTheme`, `CancelTheme`, `ClosePalette`, `CloseStats`, `ShowThemes`,
//! `ShowStats`, `QuitNow`) and
//! the model closes it. What a popup shows is pushed through attributes
//! before it gets the focus, built by the popup itself
//! (`ComposerPane::attributes`, `ConfirmPopup::attributes`):
//!
//! - `Composer`: `Title` is the box title (" comment ", " comment on item ",
//!   or " edit remark "), `Text` the quoted target, `Value` the text the
//!   editor opens with (a kept draft or the remark being edited).
//! - `Confirm`: `Title` (" quit ", " delete remark ", " approve draft ", or
//!   " delete task ") and `Text` (the question).
//! - `Help`: nothing.
//! - `Legend`: nothing; it takes the theme in use when it opens.
//! - `Themes`: nothing; it starts on the theme already in use.
//! - `Palette`: nothing; its static table fills it.
//! - `Stats`: nothing; the model hands the collected snapshot to its
//!   constructor.
//!
//! Keys are read on the main thread (`Model::event_loop`); only the stored-task
//! worker runs on a second thread. Behavior tests start the same model and
//! reach the focused component through `Model::handle`, like the event loop.
//! Ctrl-C and Ctrl-D are keys like any other: whichever component has the
//! focus turns them into `QuitNow` (`quit_now`).

#[path = "store_worker.rs"]
mod store_worker;

use std::collections::HashMap;
use std::io::{BufWriter, Stdout};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use specdev_api::routes::{MessageKind, ThreadDetail, ThreadSummary};
use specdev_api::task::Status;
use tuirealm::application::Application;
use tuirealm::component::AppComponent;
use tuirealm::event::{Event, Key, KeyEvent, KeyModifiers, NoUserEvent};
use tuirealm::listener::EventListenerCfg;
use tuirealm::props::{AttrValue, Attribute};
use tuirealm::ratatui::backend::CrosstermBackend;
use tuirealm::ratatui::crossterm::event::{
    self as xterm, Event as XtermEvent, KeyEventKind as XtermKeyEventKind,
};
use tuirealm::ratatui::crossterm::terminal::{
    BeginSynchronizedUpdate, EndSynchronizedUpdate,
};
use tuirealm::ratatui::crossterm::{execute, queue};
use tuirealm::ratatui::layout::{Constraint, Layout, Rect};
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{Block, BorderType, Paragraph};
use tuirealm::ratatui::{Frame, Terminal};

use super::browser::{Browser, Group, TASK_KEY_PREFIX};
use super::composer::ComposerPane;
use super::confirm::ConfirmPopup;
use super::doc::{Doc, FileKind, remark_text};
use super::files::FilesPane;
use super::help::{HelpPopup, LegendPopup};
use super::mail::{MailPane, describe_error};
use super::palette::CommandPalette;
use super::picker::ThemePicker;
use super::stats::ProjectStats;
use super::stats_popup::StatsPopup;
use super::stored::StoredTaskView;
use super::theme::Theme;
use super::themes::{self, Settings};
use super::view::DocView;
use super::{POLL, Pending, short, stamp};
use crate::Error;
use crate::config::{Config, Palette, RawPalette};
use crate::lock::{ProjectLock, write_atomic};
use crate::md::DocKind;
use crate::service::Client;
use crate::task::cache::{Cache, TaskClient};
#[cfg(test)]
pub(crate) use store_worker::MailClient;
pub(crate) use store_worker::StoredView;
use store_worker::{OpenRefresh, Request, Response, StoreWorker};

/// The caller name the TUI sends on its read-only mail requests.
pub(crate) const MAIL_AGENT: &str = "tui";

/// Stored tasks refresh on the reload tick, never in a tight loop.
const TASK_REFRESH: Duration = Duration::from_secs(10);
/// The mail screen polls the thread list about this often while the TUI runs.
const MAIL_POLL: Duration = Duration::from_secs(5);
/// The worker can wait for a silent server without freezing key handling.
const TASK_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a confirmed stored write says `saved` in the status bar.
const STORE_RESULT: Duration = Duration::from_secs(2);

/// The user's `~/.specdev/tui.toml`; behavior tests stay off the operator's
/// home directory and run on the default theme.
fn user_settings() -> (Settings, Option<String>) {
    if cfg!(test) {
        (Settings::default(), None)
    } else {
        Settings::load()
    }
}

/// Persist the user's theme choice; behavior tests never touch the real home.
fn save_settings(settings: &Settings) -> Result<(), Error> {
    if cfg!(test) { Ok(()) } else { settings.save() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Id {
    Files,
    View,
    Mail,
    Composer,
    Help,
    Legend,
    Themes,
    Palette,
    Stats,
    Confirm,
}

/// The whole screen: the work screen (files and view) or the mail screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Work,
    Mail,
}

/// What a component asks the model to do. Workers may append variants
/// (end of the enum, with a short doc comment); orch owns the rest.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// The files pane moved to the file at this path: preview it.
    Preview(PathBuf),
    /// Focus the document view (`→`, Enter on a file).
    FocusView,
    /// Focus the files pane (`←`, Esc in block mode).
    FocusFiles,
    /// Open the composer on a target: block, and item in item mode. A
    /// `^^^`/`&&&` marker block composes for the block it belongs to.
    Compose {
        block: usize,
        item: Option<usize>,
    },
    /// Enter/`e`: reword an open remark, or compose a follow-up/new remark.
    Edit {
        block: usize,
        item: Option<usize>,
    },
    /// Ask to delete the target's last `^^^` (confirm if configured).
    Delete {
        block: usize,
        item: Option<usize>,
    },
    /// The composer's text was submitted.
    Submit(String),
    /// The composer was closed with Esc; its text is kept as a draft.
    Cancel(String),
    /// The confirm popup's answer.
    Confirmed(bool),
    /// `b`: hide or show the files pane; hiding moves the focus to the view.
    ToggleFiles,
    ShowHelp,
    CloseHelp,
    /// `L`: show the legend of the task icons.
    ShowLegend,
    CloseLegend,
    /// `q`/Esc at the top: quit (confirm if configured).
    Quit,
    /// Show this text in the notice bar.
    Notice(String),
    /// Tab or Shift-Tab: switch between the work and mail screens.
    SwitchScreen,
    /// The mail screen's selected thread changed: load its messages.
    MailSelect,
    /// `r`/`s` from either pane: the files pane takes the focus and its
    /// cursor goes to the first file of the group.
    JumpTo(Group),
    /// `[`/`]` from either pane: as `JumpTo`, for the previous/next group.
    JumpGroup(i32),
    /// `c` from either pane: the view takes the focus, and the composer
    /// opens on the block (or item) under its cursor.
    ComposeCursor,
    /// Enter/`e` in the view: act on the target's newest thread line.
    EditCursor,
    /// Esc in the files pane: it leaves the view's list first when the item
    /// cursor outlived a pane switch, else it quits like `Quit`.
    EscFiles,
    /// Enter on an empty comment: the composer closes, nothing is written
    /// and nothing is kept.
    Discard,
    /// Ctrl-C or Ctrl-D: quit at once, whatever is open.
    QuitNow,
    /// Toggle the stored-task checkbox under the cursor.
    TickCursor,
    /// `a`: ask to approve the stored draft that is open.
    ApproveTask,
    DeleteTask,
    /// `t`: open the theme picker over the panes.
    ShowThemes,
    /// Step the picker's cursor: preview this built-in theme.
    PreviewTheme(String),
    /// Enter in the picker: keep and save this built-in theme.
    KeepTheme(String),
    /// Esc in the picker: put the previous theme back.
    CancelTheme,
    /// Ctrl+P: open the command palette over the panes.
    ShowPalette,
    /// Esc in the palette: close it without running anything.
    ClosePalette,
    /// The palette's Statistics entry: collect the snapshot and open it.
    ShowStats,
    /// Esc or q in the statistics popup: close it.
    CloseStats,
}

/// What the open composer is aimed at: a Markdown `^^^` line in a spec or
/// in a stored task body. The model keeps it, so the write is decided here;
/// the component only holds the text being typed.
#[derive(Debug, Clone)]
pub struct Target {
    /// The block commented, and the list item in item mode. On a marker
    /// block, the content block that marker belongs to.
    pub block: usize,
    pub item: Option<usize>,
    /// Source lines the comment belongs to: the item's, or the block's.
    pub span: RangeInclusive<usize>,
    /// Editing an existing `^^^`: its source line and original text.
    pub edit: Option<(usize, String)>,
    /// The stored task and target quote read when a remote composer opened.
    pub stored_id: Option<String>,
    pub stored_quote: Option<String>,
}

#[derive(Debug, Clone)]
struct PendingWrite {
    id: u64,
    request: Request,
}

pub struct Model {
    pub app: Application<Id, Msg, NoUserEvent>,
    pub root: PathBuf,
    pub theme: Theme,
    /// The built-in theme chosen in `~/.specdev/tui.toml`.
    pub theme_name: String,
    /// `[tui.palette]` overrides as written, kept so the picker can resolve
    /// another theme at runtime.
    pub palette_overrides: RawPalette,
    pub browser: Browser,
    pub doc: Option<Doc>,
    pub notice: String,
    pub confirm_delete: bool,
    pub confirm_quit: bool,
    /// `[tui] files_width`: the files pane's fixed width before clamping.
    files_width: u16,
    /// `[tui] gutter`: the view's source-line gutter.
    gutter: bool,
    /// `b`: the files pane is hidden and the view takes the whole width.
    files_hidden: bool,
    pub quit: bool,
    /// The pane that has the focus, or had it before a popup opened.
    pane: Id,
    /// The screen on display; each keeps its own cursor and scroll.
    screen: Screen,
    /// Last mail list poll; `None` means the first poll is still due.
    last_mail_poll: Option<Instant>,
    /// The last mail poll failed: the mail screen shows `stale`.
    mail_stale: bool,
    /// Whether the first thread list has been adopted (no notices for it).
    mail_initialized: bool,
    /// Message counts from the last mail poll, in memory only.
    mail_counts: HashMap<String, usize>,
    /// What the open composer is aimed at; `None` while none is open.
    target: Option<Target>,
    /// Comment text kept across composer closes, keyed by the target span.
    draft: Option<(RangeInclusive<usize>, String)>,
    /// The question the confirm popup is asking: one slot, so delete and quit
    /// prompts can never be open at once.
    pending: Option<Pending>,
    /// Last stored-task refresh request; `None` means startup still owes one.
    last_task_refresh: Option<Instant>,
    /// Remote reads and writes, owned by the app but run off the UI thread.
    store: StoreWorker,
    /// Last store refusal or transport error, shown in the footer.
    store_error: String,
    /// The open stored task and its timeline, as last confirmed by the worker.
    stored: Option<StoredView>,
    /// Accepted writes whose predictions are still shown, in send order.
    pending_writes: Vec<PendingWrite>,
    /// The version whose open-task events were actually fetched.
    events_fetched: Option<(String, u64)>,
    /// A short-lived `saved` result; refusals use `store_error` until a key.
    store_result: Option<(Instant, String)>,
}

impl Model {
    /// The app for the project at `root`, with the first file previewed and
    /// the files pane focused; `run` drives it, and the behavior tests drive
    /// it headless.
    pub fn new(root: &Path) -> Result<Self, Error> {
        Self::new_with_browser(root, Browser::load(root))
    }

    /// Start behavior tests on a specific cache without touching the socket or
    /// the operator's home directory.
    #[cfg(test)]
    pub(crate) fn with_browser(
        root: &Path,
        browser: Browser,
    ) -> Result<Self, Error> {
        Self::new_with_browser(root, browser)
    }

    fn new_with_browser(root: &Path, browser: Browser) -> Result<Self, Error> {
        let config = Config::load(root)?;
        let cache = browser.cache().cloned().unwrap_or_else(|| {
            Cache::load_from(crate::calllog::project(root), &root.join("cache"))
        });
        let client = Client::from_env()
            .map(|client| client.with_timeout(TASK_TIMEOUT))
            .map_err(|error| error.to_string());
        let store = StoreWorker::spawn(config.clone(), cache, client);
        Self::build(root, browser, config, store)
    }

    /// Start tests on an in-memory store without touching the operator's
    /// socket or snapshot directory.
    #[cfg(test)]
    pub(crate) fn with_store<C>(
        root: &Path,
        browser: Browser,
        client: C,
    ) -> Result<Self, Error>
    where
        C: crate::task::cache::StoreClient + MailClient + Send + 'static,
    {
        let config = Config::load(root)?;
        let cache = browser.cache().cloned().unwrap_or_else(|| {
            Cache::load_from(crate::calllog::project(root), &root.join("cache"))
        });
        let store = StoreWorker::spawn(config.clone(), cache, Ok(client));
        Self::build(root, browser, config, store)
    }

    fn build(
        root: &Path,
        browser: Browser,
        config: Config,
        store: StoreWorker,
    ) -> Result<Self, Error> {
        if !root.join("specs").is_dir() {
            return Err(Error::Usage(
                "No specs/ directory found. Run `specdev init` first.".to_string(),
            ));
        }
        let palette_overrides = config.tui.palette.clone();
        let (settings, warning) = user_settings();
        let theme =
            Theme::resolve(&themes::palette(&palette_overrides, &settings.theme))?;
        let project_slug = crate::calllog::project(root).id;
        let mut model = Self {
            app: Self::application(&theme),
            root: root.to_path_buf(),
            theme,
            theme_name: settings.theme,
            palette_overrides,
            browser,
            doc: None,
            notice: warning.unwrap_or_default(),
            confirm_delete: config.tui.confirm_delete,
            confirm_quit: config.tui.confirm_quit,
            files_width: config.tui.files_width,
            gutter: config.tui.gutter,
            files_hidden: false,
            quit: false,
            pane: Id::Files,
            screen: Screen::Work,
            last_mail_poll: None,
            mail_stale: false,
            mail_initialized: false,
            mail_counts: HashMap::new(),
            target: None,
            draft: None,
            pending: None,
            last_task_refresh: None,
            store,
            store_error: String::new(),
            stored: None,
            pending_writes: Vec::new(),
            events_fetched: None,
            store_result: None,
        };
        if let Some(mail) = model.mail_view_mut() {
            mail.set_project_slug(project_slug);
        }
        // The first file is visible without a keypress, like every later move.
        model.apply_layout();
        model.sync_files();
        Ok(model)
    }

    /// The palette the picker resolves when it switches to `theme`:
    /// `[tui.palette]` overrides first, then that theme, then the default.
    pub fn palette_for(&self, theme: &str) -> Palette {
        themes::palette(&self.palette_overrides, theme)
    }

    /// Hand the layout config to the mounted panes.
    fn apply_layout(&mut self) {
        let files_width = self.files_width;
        if let Some(files) = self.files_mut() {
            files.set_files_width(files_width);
        }
        let gutter = self.gutter;
        if let Some(view) = self.view_mut() {
            view.set_gutter(gutter);
        }
        if let Some(task) = self.task_view_mut() {
            task.set_gutter(gutter);
        }
    }

    /// Resolve `name` and hand it to every mounted pane and the status bar,
    /// keeping each pane's cursor, scroll, folds, and drafts.
    fn apply_theme(&mut self, name: &str) {
        let theme = match Theme::resolve(&self.palette_for(name)) {
            Ok(theme) => theme,
            Err(error) => {
                self.notice = error.to_string();
                return;
            }
        };
        self.theme = theme.clone();
        if let Some(files) = self.files_mut() {
            files.set_theme(theme.clone());
        }
        if let Some(view) = self.view_mut() {
            view.set_theme(theme.clone());
        }
        if let Some(task) = self.task_view_mut() {
            task.set_theme(theme.clone());
        }
        if let Some(mail) = self.mail_view_mut() {
            mail.set_theme(theme);
        }
    }

    /// The view with its two panes mounted and the files pane focused. It
    /// has no ports: `event_loop` reads the keys itself. The ids are typed
    /// and the view starts empty, so mounting cannot fail.
    fn application(theme: &Theme) -> Application<Id, Msg, NoUserEvent> {
        let mut app = Application::init(EventListenerCfg::default());
        app.mount(Id::Files, Box::new(FilesPane::new(theme.clone())), vec![])
            .expect("a fresh view has no files pane yet");
        app.mount(Id::View, Box::new(DocView::new(theme.clone())), vec![])
            .expect("a fresh view has no document view yet");
        app.mount(Id::Mail, Box::new(MailPane::new(theme.clone())), vec![])
            .expect("a fresh view has no mail screen yet");
        app.active(&Id::Files).expect("the files pane is mounted");
        app
    }

    /// Feed one event to the focused component and apply the messages it
    /// returns. The event loop and the behavior tests both go through here.
    pub fn handle(&mut self, event: &Event<NoUserEvent>) {
        if matches!(event, Event::Keyboard(_)) {
            self.store_error.clear();
            if self.notice == "offline: read only" {
                self.notice.clear();
            }
        }
        let Some(id) = self.app.focus().copied() else {
            return;
        };
        let msg = self.app.get_component_mut(&id).and_then(|c| c.on(event));
        self.apply(msg);
    }

    /// Apply a message, then each follow-up it returns.
    fn apply(&mut self, msg: Option<Msg>) {
        let mut next = msg;
        while let Some(msg) = next {
            next = self.update(msg);
        }
    }

    /// Apply one message; may return a follow-up message.
    pub fn update(&mut self, msg: Msg) -> Option<Msg> {
        match msg {
            Msg::Notice(text) => self.notice = text,
            Msg::Quit => self.start_quit(),
            Msg::QuitNow => self.quit = true,
            // Esc on the files pane first leaves the view's list: the item
            // cursor outlives a pane switch.
            Msg::EscFiles => {
                if !self.leave_view_items() {
                    self.start_quit();
                }
            }
            Msg::ShowHelp => {
                self.open_popup(Id::Help, Box::new(HelpPopup::default()), []);
            }
            Msg::CloseHelp => self.close_popup(Id::Help),
            Msg::ShowLegend => {
                let legend = LegendPopup::new(self.theme.clone());
                self.open_popup(Id::Legend, Box::new(legend), []);
            }
            Msg::CloseLegend => self.close_popup(Id::Legend),
            Msg::ShowPalette => {
                let palette = CommandPalette::new(self.theme.clone());
                self.open_popup(Id::Palette, Box::new(palette), []);
            }
            Msg::ClosePalette => self.close_popup(Id::Palette),
            Msg::ShowThemes => {
                // An entry runs from the palette: close it before it opens.
                self.close_popup(Id::Palette);
                let picker = ThemePicker::new(&self.theme_name, self.theme.clone());
                self.open_popup(Id::Themes, Box::new(picker), []);
            }
            Msg::ShowStats => {
                self.close_popup(Id::Palette);
                let cached = self.browser.tasks_stale();
                let tasks =
                    self.browser.cache().map(|cache| cache.tasks.as_slice());
                let now = chrono::Utc::now().timestamp_millis();
                match ProjectStats::collect(&self.root, tasks, now) {
                    Ok(mut stats) => {
                        stats.tasks_cached = cached;
                        let popup = StatsPopup::new(stats, self.theme.clone());
                        self.open_popup(Id::Stats, Box::new(popup), []);
                    }
                    Err(error) => {
                        self.notice = format!("statistics: {error}");
                    }
                }
            }
            Msg::CloseStats => self.close_popup(Id::Stats),
            Msg::PreviewTheme(name) => self.apply_theme(&name),
            Msg::KeepTheme(name) => {
                self.close_popup(Id::Themes);
                self.theme_name = name.clone();
                self.apply_theme(&name);
                if let Err(error) = save_settings(&Settings { theme: name }) {
                    self.notice = format!("cannot save theme: {error}");
                }
            }
            Msg::CancelTheme => {
                self.close_popup(Id::Themes);
                let name = self.theme_name.clone();
                self.apply_theme(&name);
            }
            // The view has something to show only once a file is previewed.
            Msg::FocusView => {
                if self.doc.is_some() {
                    self.focus_pane(Id::View);
                }
            }
            Msg::FocusFiles => self.focus_pane(Id::Files),
            Msg::SwitchScreen => self.switch_screen(),
            Msg::MailSelect => self.queue_mail_selected(),
            Msg::JumpTo(group) => {
                self.focus_pane(Id::Files);
                let msg = self.files_mut().and_then(|files| files.jump_to(group));
                self.apply(msg);
            }
            Msg::JumpGroup(delta) => {
                self.focus_pane(Id::Files);
                let msg =
                    self.files_mut().and_then(|files| files.jump_group(delta));
                self.apply(msg);
            }
            Msg::Preview(path) => self.preview(&path),
            Msg::ComposeCursor => {
                self.focus_pane(Id::View);
                return self.at_cursor(false);
            }
            Msg::EditCursor => {
                self.focus_pane(Id::View);
                return self.at_cursor(true);
            }
            Msg::Compose { block, item } => return self.start_compose(block, item),
            Msg::Edit { block, item } => self.start_edit(block, item),
            Msg::Submit(text) => self.submit(&text),
            Msg::Discard => self.discard_compose(),
            Msg::Cancel(text) => self.cancel_compose(&text),
            Msg::Delete { block, item } => self.start_delete(block, item),
            Msg::Confirmed(yes) => self.confirmed(yes),
            Msg::ToggleFiles => {
                self.files_hidden = !self.files_hidden;
                if self.files_hidden && self.pane == Id::Files {
                    self.focus_pane(Id::View);
                }
            }
            Msg::TickCursor => self.tick_cursor(),
            Msg::ApproveTask => self.start_approve(),
            Msg::DeleteTask => self.start_delete_task(),
        }
        None
    }

    /// Draw every mounted component: the two panes, the notice bar, then the
    /// open popups over them.
    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let [main, notice_area] =
            Layout::vertical([Constraint::Min(4), Constraint::Length(1)])
                .areas(area);
        // A popup covers a pane without taking its look: the pane it opened
        // over keeps the frame and the cursor of the focused pane.
        let covered = self.app.focus().is_some_and(|id| {
            matches!(
                id,
                Id::Composer
                    | Id::Confirm
                    | Id::Help
                    | Id::Legend
                    | Id::Themes
                    | Id::Palette
                    | Id::Stats
            )
        });
        for pane in [Id::Files, Id::View, Id::Mail] {
            let shown = match self.screen {
                Screen::Work => pane == self.pane && pane != Id::Mail,
                Screen::Mail => pane == Id::Mail,
            };
            let _ = self.app.attr(
                &pane,
                Attribute::AlwaysActive,
                AttrValue::Flag(covered && shown),
            );
        }
        let item_mode = self.screen == Screen::Work
            && self.pane == Id::View
            && self.view_in_item_mode();
        if self.screen == Screen::Mail {
            self.app.view(&Id::Mail, frame, main);
        } else if self.files_hidden {
            self.app.view(&Id::View, frame, main);
        } else {
            let files_width = self
                .files()
                .map_or(crate::config::FILES_WIDTH_DEFAULT, |files| {
                    files.width(main.width)
                });
            let [files_area, view_area] = Layout::horizontal([
                Constraint::Length(files_width),
                Constraint::Min(0),
            ])
            .areas(main);
            self.app.view(&Id::Files, frame, files_area);
            self.app.view(&Id::View, frame, view_area);
        }
        self.draw_notice(frame, notice_area, item_mode);
        for id in [
            Id::Composer,
            Id::Confirm,
            Id::Help,
            Id::Legend,
            Id::Themes,
            Id::Palette,
            Id::Stats,
        ] {
            if self.app.mounted(&id) {
                self.app.view(&id, frame, area);
            }
        }
    }

    /// The last row: the hint of the pane in use, or of the open box, with
    /// the notice in front of it when there is one.
    fn draw_notice(&self, frame: &mut Frame, area: Rect, item_mode: bool) {
        let theme = &self.theme;
        let stored = self.stored_task_open();
        let mail_hint = self.mail_view().map_or("", MailPane::hint);
        let hint = match (&self.target, &self.pending) {
            (Some(target), _) if target.edit.is_some() => {
                "Enter save · Esc keeps the draft"
            }
            (Some(_), _) => "Enter add · Esc keeps the draft",
            (None, Some(pending)) => ConfirmPopup::bar(pending).1,
            (None, None) if self.screen == Screen::Mail => mail_hint,
            (None, None) if item_mode && stored => {
                "↑↓ item · space tick · Enter/e thread · c ^^^ · d delete · a approve · ← or Esc leave list · q quit"
            }
            (None, None)
                if self.pane == Id::Files
                    && self
                        .files()
                        .and_then(FilesPane::selected_task_id)
                        .is_some() =>
            {
                "↑↓ file · PgUp/PgDn page · → view · d delete closed task · [ ] group · q quit · ? help"
            }
            (None, None) if stored => {
                "↑↓ block · PgUp/PgDn page · → list items · ← files · space tick · Enter/e thread · c ^^^ · d delete · a approve · q quit"
            }
            (None, None) if item_mode => {
                "↑↓ item · Enter/e thread · c comment item · d delete remark · ← or Esc leave list · q quit"
            }
            (None, None) if self.pane == Id::View => {
                "↑↓ block · PgUp/PgDn page · → list items · ← files · Enter/e thread · c comment · d delete remark · q quit"
            }
            (None, None) => {
                "↑↓ file · PgUp/PgDn page · → view · [ ] group · r/s · q quit · ? help"
            }
        };
        let saved = self
            .store_result
            .as_ref()
            .filter(|(at, _)| at.elapsed() < STORE_RESULT)
            .map(|(_, message)| message.as_str());
        let notice = match (self.notice.is_empty(), self.store_error.is_empty()) {
            (false, false) => format!("{} · {}", self.store_error, self.notice),
            (false, true) => self.notice.clone(),
            (true, false) => self.store_error.clone(),
            (true, true) => saved.unwrap_or_default().to_string(),
        };
        let pending = self.store.pending_count();
        let offline = match self.screen {
            Screen::Work => stored && self.browser.tasks_stale(),
            Screen::Mail => self.mail_stale,
        };
        let screen = match self.screen {
            Screen::Work => "work · Tab: mail",
            Screen::Mail => "mail · Tab: work",
        };
        let mut rest = Vec::new();
        if pending > 0 || offline {
            let status = match (pending, offline) {
                (0, true) => "stale".to_string(),
                (count, true) => format!("saving {count}… · stale"),
                (_, false) => format!("saving {pending}…"),
            };
            rest.push(Span::styled(status, theme.heading));
        } else if let Some(saved) = saved
            && saved != notice.as_str()
        {
            rest.push(Span::styled(saved, theme.heading));
        }
        if !notice.is_empty() {
            if !rest.is_empty() {
                rest.push(Span::raw(" · "));
            }
            rest.push(Span::styled(notice.as_str(), theme.heading));
        }
        let mut spans = vec![Span::styled(format!("{screen} · "), theme.muted)];
        if rest.is_empty() {
            spans.push(Span::styled(hint, theme.muted));
        } else {
            spans.extend(rest);
            spans.push(Span::styled(format!("  — {hint}"), theme.muted));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    /// A mounted component as its concrete type, for typed setters.
    pub fn component_mut<C: AppComponent<Msg, NoUserEvent>>(
        &mut self,
        id: Id,
    ) -> Option<&mut C> {
        let c = self.app.get_component_mut(&id)?;
        let any: &mut dyn std::any::Any = c;
        any.downcast_mut::<C>()
    }

    /// A mounted component as its concrete type, read-only.
    pub fn component<C: AppComponent<Msg, NoUserEvent>>(
        &self,
        id: Id,
    ) -> Option<&C> {
        self.app.get_component(&id)?.as_any().downcast_ref::<C>()
    }

    pub fn files(&self) -> Option<&FilesPane> {
        self.component(Id::Files)
    }

    pub fn view(&self) -> Option<&DocView> {
        self.component(Id::View)
    }

    pub fn mail_view(&self) -> Option<&MailPane> {
        self.component(Id::Mail)
    }

    fn mail_view_mut(&mut self) -> Option<&mut MailPane> {
        self.component_mut(Id::Mail)
    }

    pub(crate) fn task_view(&self) -> Option<&StoredTaskView> {
        self.component(Id::View)
    }

    fn task_view_mut(&mut self) -> Option<&mut StoredTaskView> {
        self.component_mut(Id::View)
    }

    fn stored_task_open(&self) -> bool {
        self.doc
            .as_ref()
            .is_some_and(|doc| doc.kind == FileKind::Task)
    }

    fn view_in_item_mode(&self) -> bool {
        self.view().is_some_and(DocView::in_item_mode)
            || self.task_view().is_some_and(StoredTaskView::in_item_mode)
    }

    fn leave_view_items(&mut self) -> bool {
        self.view_mut().is_some_and(DocView::leave_items)
            || self
                .task_view_mut()
                .is_some_and(StoredTaskView::leave_items)
    }

    #[cfg(test)]
    pub(crate) fn store_pending(&self) -> bool {
        self.store.pending_count() > 0
    }

    #[cfg(test)]
    pub(crate) fn store_pending_count(&self) -> usize {
        self.store.pending_count()
    }

    #[cfg(test)]
    pub(crate) fn store_busy(&self) -> bool {
        self.store.busy()
    }

    #[cfg(test)]
    pub(crate) fn store_error(&self) -> &str {
        &self.store_error
    }

    #[cfg(test)]
    pub(crate) fn force_mail_poll(&mut self) {
        self.last_mail_poll = None;
    }

    #[cfg(test)]
    pub(crate) fn stored_view(&self) -> Option<&StoredView> {
        self.stored.as_ref()
    }

    fn task_version(&self, id: &str) -> u64 {
        self.task_view()
            .filter(|view| view.task().is_some_and(|task| task.id == id))
            .map(StoredTaskView::version)
            .or_else(|| {
                self.stored
                    .as_ref()
                    .filter(|view| view.task.id == id)
                    .map(|view| view.task.version)
            })
            .unwrap_or(0)
    }

    /// Queue a checkbox change; `index` is zero-based within `section`.
    pub(crate) fn tick_task(
        &mut self,
        id: &str,
        section: &str,
        index: usize,
        undo: bool,
    ) -> bool {
        self.send_store(Request::Tick {
            id: id.to_string(),
            version: self.task_version(id),
            section: section.to_string(),
            index,
            undo,
        })
    }

    fn remark_task(
        &mut self,
        id: &str,
        version: u64,
        target: &Target,
        text: &str,
    ) -> bool {
        let quote = target.stored_quote.clone().or_else(|| {
            self.task_view()
                .and_then(|view| view.body_doc())
                .filter(|doc| doc.blocks.get(target.block).is_some())
                .map(|doc| doc.target_quote(target.block, target.item))
        });
        let Some(quote) = quote else {
            self.notice = "stored task changed — comment cancelled".to_string();
            return false;
        };
        let request = match &target.edit {
            Some((line, original)) => Request::ReplaceRemark {
                id: id.to_string(),
                version,
                block: target.block,
                item: target.item,
                quote,
                line: *line,
                original: original.clone(),
                text: text.to_string(),
            },
            None => Request::Remark {
                id: id.to_string(),
                version,
                block: target.block,
                item: target.item,
                quote,
                text: text.to_string(),
            },
        };
        self.send_store(request)
    }

    fn send_store(&mut self, request: Request) -> bool {
        self.store_error.clear();
        self.store_result = None;
        self.notice.clear();
        if let Some(view) = self.task_view().filter(|view| {
            request
                .task_id()
                .is_some_and(|id| view.task().is_some_and(|task| task.id == id))
        }) && let Some(task) = view.task()
            && let Err(message) = request.predict(task)
        {
            self.notice = message;
            return false;
        }
        match self.store.send(request.clone()) {
            Ok(id) => {
                self.pending_writes.push(PendingWrite { id, request });
                self.rebuild_stored_prediction();
                true
            }
            Err(message) => {
                self.store_error = message;
                false
            }
        }
    }

    /// Reapply every queued write to the last confirmed task. This keeps the
    /// shown body ahead of the network without letting an older refresh
    /// replace it, and records exactly which predicted source lines are gray.
    fn rebuild_stored_prediction(&mut self) {
        let Some(id) = self.open_task_id().map(str::to_string) else {
            return;
        };
        let Some(confirmed) = self
            .stored
            .as_ref()
            .filter(|view| view.task.id == id)
            .cloned()
        else {
            return;
        };
        let queued: Vec<_> = self
            .pending_writes
            .iter()
            .filter(|pending| pending.request.task_id() == Some(id.as_str()))
            .map(|pending| pending.request.clone())
            .collect();
        let mut task = confirmed.task;
        let mut muted = Vec::new();
        for request in queued {
            let Ok(next) = request.predict(&task) else {
                break;
            };
            if let Some(change) = body_change(&task.body, &next.body) {
                change.advance(&mut muted);
            }
            task = next;
        }
        let events = confirmed.events.events;
        self.open_stored_view(task, events, false);
        if let Some(view) = self.task_view_mut() {
            view.set_muted_lines(&muted);
        }
    }

    fn files_mut(&mut self) -> Option<&mut FilesPane> {
        self.component_mut(Id::Files)
    }

    fn view_mut(&mut self) -> Option<&mut DocView> {
        self.component_mut(Id::View)
    }

    /// Give the focus to a pane. Panes are always mounted, so this cannot miss.
    /// Focusing the files pane shows it again if `b` hid it.
    fn focus_pane(&mut self, id: Id) {
        if id == Id::Files {
            self.files_hidden = false;
        }
        self.pane = id;
        let _ = self.app.active(&id);
    }

    /// Tab / Shift-Tab: switch between the work screen and the mail screen.
    /// Each screen keeps its own cursor, scroll, and folds because both stay
    /// mounted; the work screen returns to the pane it had.
    fn switch_screen(&mut self) {
        self.screen = match self.screen {
            Screen::Work => Screen::Mail,
            Screen::Mail => Screen::Work,
        };
        match self.screen {
            Screen::Work => self.focus_pane(self.pane),
            Screen::Mail => {
                let _ = self.app.active(&Id::Mail);
            }
        }
    }

    fn queue_mail_selected(&mut self) {
        let Some(id) = self
            .mail_view()
            .and_then(MailPane::cursor_thread_id)
            .map(str::to_string)
        else {
            return;
        };
        let _ = self.store.send(Request::MailThread {
            id,
            watch: false,
            from_count: 0,
        });
    }

    fn mail_poll_due(&self) -> bool {
        self.last_mail_poll
            .is_none_or(|at| at.elapsed() >= MAIL_POLL)
    }

    fn queue_mail_list(&mut self) -> bool {
        if !self.mail_poll_due() || self.store.mail_listing() {
            return false;
        }
        self.last_mail_poll = Some(Instant::now());
        match self.store.send(Request::MailList) {
            Ok(_) => false,
            Err(message) => self.mail_failed(&message),
        }
    }

    /// Record a failed mail poll: the pane and the notice bar say why in
    /// plain words, and `stale` keeps the last threads.
    fn mail_failed(&mut self, message: &str) -> bool {
        let text = format!("mail: {}", describe_error(message));
        let changed = self.notice != text || !self.mail_stale;
        self.mail_stale = true;
        self.notice = text.clone();
        if let Some(mail) = self.mail_view_mut() {
            mail.set_stale(true);
            mail.set_error(Some(text));
        }
        changed || self.screen == Screen::Mail
    }

    fn clear_mail_error(&mut self) {
        let shown = self
            .mail_view()
            .and_then(MailPane::error)
            .map(str::to_string);
        if let Some(error) = shown
            && self.notice == error
        {
            self.notice.clear();
        }
        if let Some(mail) = self.mail_view_mut() {
            mail.set_error(None);
        }
    }

    /// Adopt one thread-list poll: compare counts with the last poll, queue a
    /// detail fetch for threads that grew, and push the shown list.
    fn adopt_mail_list(
        &mut self,
        result: Result<Vec<ThreadSummary>, String>,
    ) -> bool {
        let threads = match result {
            Ok(threads) => threads,
            Err(message) => return self.mail_failed(&message),
        };
        let initialized = self.mail_initialized;
        let mut watches = Vec::new();
        if initialized {
            for summary in &threads {
                match self.mail_counts.get(&summary.id) {
                    Some(&previous) if summary.count > previous => {
                        watches.push((summary.id.clone(), previous));
                    }
                    None => watches.push((summary.id.clone(), 0)),
                    _ => {}
                }
            }
        }
        self.mail_counts = threads
            .iter()
            .map(|summary| (summary.id.clone(), summary.count))
            .collect();
        self.mail_initialized = true;
        self.mail_stale = false;
        self.clear_mail_error();
        if let Some(mail) = self.mail_view_mut() {
            mail.set_stale(false);
        }
        let msg = self
            .mail_view_mut()
            .and_then(|mail| mail.set_threads(threads));
        self.apply(msg);
        for (id, from_count) in watches {
            let _ = self.store.send(Request::MailThread {
                id,
                watch: true,
                from_count,
            });
        }
        self.screen == Screen::Mail
    }

    /// Adopt one fetched thread. A watched fetch reports the new report or
    /// question in the status-bar notice; the detail is shown only if it is
    /// still the selected thread.
    fn adopt_mail_thread(
        &mut self,
        id: String,
        watch: bool,
        from_count: usize,
        result: Result<ThreadDetail, String>,
    ) -> bool {
        let detail = match result {
            Ok(detail) => detail,
            Err(message) => return self.mail_failed(&message),
        };
        self.clear_mail_error();
        let mut changed = false;
        if watch {
            let subject = detail.thread.subject.clone();
            let mut notice = None;
            if detail.messages.len() > from_count {
                for message in &detail.messages[from_count..] {
                    if matches!(
                        message.kind,
                        MessageKind::Report | MessageKind::Question
                    ) {
                        notice = Some(format!(
                            "mail: {} from {}: {}",
                            message.kind.as_str(),
                            message.from,
                            subject
                        ));
                    }
                }
            }
            if let Some(text) = notice {
                self.notice = text;
                changed = true;
            }
        }
        if let Some(mail) = self.mail_view_mut()
            && mail.receive_detail(&id, detail)
            && self.screen == Screen::Mail
        {
            changed = true;
        }
        changed
    }

    /// Mount a fresh popup with what it shows, and give it the focus.
    fn open_popup(
        &mut self,
        id: Id,
        component: Box<dyn AppComponent<Msg, NoUserEvent>>,
        attrs: impl IntoIterator<Item = (Attribute, AttrValue)>,
    ) {
        // `remount` mounts or replaces; a popup starts empty either way.
        let _ = self.app.remount(id, component, vec![]);
        for (attr, value) in attrs {
            let _ = self.app.attr(&id, attr, value);
        }
        let _ = self.app.active(&id);
    }

    /// Unmount a popup. Closing the one that has the focus hands the focus
    /// back to the pane it covered.
    fn close_popup(&mut self, id: Id) {
        if self.app.mounted(&id) {
            let _ = self.app.umount(&id);
        }
        // Never leave the model without a focused component: keys would be
        // dropped and the event loop would stop responding.
        if self.app.focus().is_none() {
            self.focus_pane(self.pane);
        }
    }

    /// Push the browser to the files pane; a cursor that had to move
    /// previews its new file.
    fn sync_files(&mut self) {
        let browser = self.browser.clone();
        let msg = self
            .files_mut()
            .and_then(|files| files.set_browser(&browser));
        self.apply(msg);
    }

    /// Push the open file to the view: a preview starts at its top, a reload
    /// keeps its place.
    fn push_doc(&mut self, fresh: bool) {
        if self.stored_task_open() {
            return;
        }
        self.ensure_doc_view();
        let doc = self.doc.clone();
        if let Some(view) = self.view_mut()
            && let Some(doc) = doc
        {
            if fresh {
                view.open(doc);
            } else {
                view.reload(doc);
            }
        }
    }

    fn ensure_doc_view(&mut self) {
        if self.view().is_some() {
            return;
        }
        let _ = self.app.remount(
            Id::View,
            Box::new(DocView::new(self.theme.clone())),
            vec![],
        );
        let gutter = self.gutter;
        if let Some(view) = self.view_mut() {
            view.set_gutter(gutter);
        }
        if self.pane == Id::View {
            let _ = self.app.active(&Id::View);
        }
    }

    /// Open a file without moving focus: the view starts at its top.
    fn preview(&mut self, path: &Path) {
        let label = path
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if let Some(task) = self.browser.task(path).cloned() {
            self.notice.clear();
            let events = self
                .stored
                .as_ref()
                .filter(|view| view.task.id == task.id)
                .map(|view| view.events.clone())
                .unwrap_or_else(|| specdev_api::task::TaskEvents {
                    events: Vec::new(),
                });
            self.doc = Some(Doc::from_task(&task));
            self.stored = Some(StoredView {
                task: task.clone(),
                events: events.clone(),
            });
            let task_id = task.id.clone();
            self.open_stored_view(task, events.events, true);
            if self
                .pending_writes
                .iter()
                .any(|pending| pending.request.task_id() == Some(task_id.as_str()))
            {
                self.rebuild_stored_prediction();
            }
            self.queue_task_refresh_now();
            return;
        }
        match Doc::open(path) {
            Ok(doc) => {
                self.notice.clear();
                self.doc = Some(doc);
                self.push_doc(true);
            }
            Err(e) => self.notice = format!("cannot open {label}: {e}"),
        }
    }

    fn open_stored_view(
        &mut self,
        task: specdev_api::task::Task,
        events: Vec<specdev_api::task::TaskEvent>,
        fresh: bool,
    ) {
        if self.task_view().is_none() {
            let _ = self.app.remount(
                Id::View,
                Box::new(StoredTaskView::new(self.theme.clone())),
                vec![],
            );
            let gutter = self.gutter;
            if let Some(view) = self.task_view_mut() {
                view.set_gutter(gutter);
            }
            if self.pane == Id::View {
                let _ = self.app.active(&Id::View);
            }
        }
        if let Some(view) = self.task_view_mut() {
            if fresh {
                view.open(task, events);
            } else {
                view.reload(task, events);
            }
        }
    }

    /// `c`/Enter/`e` from either pane: act on the view's target.
    fn at_cursor(&self, edit: bool) -> Option<Msg> {
        let (block, item) = if self.stored_task_open() {
            self.task_view()?.target()?
        } else {
            self.view()?.target()?
        };
        Some(if edit {
            Msg::Edit { block, item }
        } else {
            Msg::Compose { block, item }
        })
    }

    /// `c`: always add a new remark on the target. A `^^^`/`&&&` marker
    /// block is part of the block it belongs to, and the new line lands after
    /// the target's newest marker.
    fn start_compose(&mut self, block: usize, item: Option<usize>) -> Option<Msg> {
        if self.stored_task_open() {
            return self.start_stored_compose(block, item);
        }
        let doc = self.doc.as_ref()?;
        // A marker block composes for the content block it belongs to, as a
        // whole; any other block is its own target.
        let (block, item) = match doc.attached_to(block) {
            Some(owner) if owner != block => (owner, None),
            _ => (block, item),
        };
        let vb = doc.blocks.get(block)?;
        if !vb.commentable {
            self.notice = vb.reason.to_string();
            return None;
        }
        let span = doc.target_span(block, item);
        let quote = doc.target_quote(block, item);
        self.notice.clear();
        let text = self.take_draft(&span);
        let target = Target {
            block,
            item,
            span,
            edit: None,
            stored_id: None,
            stored_quote: None,
        };
        self.open_composer(target, quote, text);
        None
    }

    /// `c` on a stored task: compose a `^^^` for the cursor target, placed as
    /// in a Markdown file: under the picked list item, else after the block.
    fn start_stored_compose(
        &mut self,
        block: usize,
        item: Option<usize>,
    ) -> Option<Msg> {
        if !self.stored_writable() {
            return None;
        }
        let view = self.task_view()?;
        let task = view.task()?;
        let stored_id = Some(task.id.clone());
        let Some(doc) = view
            .body_doc()
            .filter(|doc| doc.blocks.get(block).is_some())
        else {
            self.notice = "no task body block here".to_string();
            return None;
        };
        // A marker block composes for the content block it belongs to.
        let (block, item) = match doc.attached_to(block) {
            Some(owner) if owner != block => (owner, None),
            _ => (block, item),
        };
        let vb = &doc.blocks[block];
        if !vb.commentable {
            self.notice = vb.reason.to_string();
            return None;
        }
        let span = doc.target_span(block, item);
        let quote = doc.target_quote(block, item);
        let text = self.take_draft(&span);
        self.open_composer(
            Target {
                block,
                item,
                span,
                edit: None,
                stored_id,
                stored_quote: Some(quote.clone()),
            },
            quote,
            text,
        );
        None
    }

    /// `a`: ask to approve the open stored draft. Only a draft with no open
    /// `^^^` remark is asked about; the answer goes through `confirmed`.
    fn start_approve(&mut self) {
        if !self.stored_task_open() {
            self.notice = "approval needs a stored task".to_string();
            return;
        }
        if !self.stored_writable() {
            return;
        }
        let Some(view) = self.task_view() else {
            return;
        };
        let version = view.version();
        let Some(task) = view.task().cloned() else {
            return;
        };
        if task.status != Status::Draft {
            self.notice =
                format!("only a draft is approved; {} is {}", task.id, task.status);
            return;
        }
        if task.approved {
            self.notice = format!("{} is already approved", task.id);
            return;
        }
        let open = crate::scan::count_markers(&task.body).0;
        if open > 0 {
            self.notice = format!(
                "{open} open ^^^ remark(s): wait for the answers, then approve"
            );
            return;
        }
        self.ask(Pending::Approve {
            id: task.id,
            version,
            title: task.title,
        });
    }

    fn start_delete_task(&mut self) {
        let Some(id) = self.files().and_then(FilesPane::selected_task_id) else {
            return;
        };
        let Some(task) = self
            .task_view()
            .and_then(StoredTaskView::task)
            .filter(|task| task.id == id)
            .cloned()
        else {
            return;
        };
        if !self.stored_writable() {
            return;
        }
        if !matches!(task.status, Status::Done | Status::Dropped) {
            self.notice = format!(
                "only done or dropped tasks can be deleted; {} is {}",
                task.id, task.status
            );
            return;
        }
        let id = task.id;
        let version = task.version;
        if self.confirm_delete {
            self.ask(Pending::DeleteTask {
                id,
                slug: task.slug.unwrap_or_default(),
                version,
                title: task.title,
            });
        } else {
            self.send_store(Request::DeleteTask { id, version });
        }
    }

    fn stored_writable(&mut self) -> bool {
        if self.browser.tasks_stale() {
            self.notice = "offline: read only".to_string();
            false
        } else {
            true
        }
    }

    /// Enter/`e`: reword the newest line only when it is an unanswered `^^^`.
    /// An answer or no thread starts a new remark, exactly like `c`.
    fn start_edit(&mut self, block: usize, item: Option<usize>) {
        if self.stored_task_open() {
            self.start_stored_edit(block, item);
            return;
        }
        let Some(doc) = &self.doc else {
            return;
        };
        let (block, item) = match doc.attached_to(block) {
            Some(owner) if owner != block => (owner, None),
            _ => (block, item),
        };
        let Some(line) = doc.open_remark(block, item) else {
            self.start_compose(block, item);
            return;
        };
        self.notice.clear();
        let original = doc.lines[line - 1].clone();
        let span = line..=line;
        let text = match self.draft.take() {
            Some((draft_span, text)) if draft_span == span => text,
            _ => remark_text(&original).to_string(),
        };
        let quote = doc.target_quote(block, item);
        self.open_composer(
            Target {
                block,
                item,
                span,
                edit: Some((line, original)),
                stored_id: None,
                stored_quote: None,
            },
            quote,
            text,
        );
    }

    fn start_stored_edit(&mut self, block: usize, item: Option<usize>) {
        if !self.stored_writable() {
            return;
        }
        let open = self.task_view().and_then(|view| {
            let doc = view.body_doc()?;
            let (block, item) = match doc.attached_to(block) {
                Some(owner) if owner != block => (owner, None),
                _ => (block, item),
            };
            let line = doc.open_remark(block, item)?;
            Some((
                view.task()?.id.clone(),
                block,
                item,
                line,
                doc.lines[line - 1].clone(),
                doc.target_quote(block, item),
            ))
        });
        let Some((id, block, item, line, original, quote)) = open else {
            self.start_stored_compose(block, item);
            return;
        };
        self.notice.clear();
        let span = line..=line;
        let text = match self.draft.take() {
            Some((draft_span, text)) if draft_span == span => text,
            _ => remark_text(&original).to_string(),
        };
        self.open_composer(
            Target {
                block,
                item,
                span,
                edit: Some((line, original)),
                stored_id: Some(id),
                stored_quote: Some(quote.clone()),
            },
            quote,
            text,
        );
    }

    /// Esc kept a draft: reopening the same target restores its text;
    /// anything else starts fresh and spends it.
    fn take_draft(&mut self, span: &RangeInclusive<usize>) -> String {
        match self.draft.take() {
            Some((draft_span, text)) if &draft_span == span => text,
            _ => String::new(),
        }
    }

    /// Open the composer on a target and give it the focus. The model keeps
    /// the target: the write is decided here, not in the component.
    fn open_composer(&mut self, target: Target, quote: String, text: String) {
        let title = match (target.edit.is_some(), target.item.is_some()) {
            (true, _) => ComposerPane::EDIT_REMARK,
            (false, true) => ComposerPane::COMMENT_ON_ITEM,
            (false, false) => ComposerPane::COMMENT,
        };
        self.target = Some(target);
        self.open_popup(
            Id::Composer,
            Box::new(ComposerPane::new(self.theme.clone())),
            ComposerPane::attributes(title, &quote, &text),
        );
    }

    /// Insert or reword the remark, taking the project lock only for the
    /// write, then reload in place. A refusal keeps the composer open.
    fn submit(&mut self, text: &str) {
        let Some(target) = self.target.clone() else {
            return;
        };
        if self.stored_task_open() {
            self.submit_stored(target, text);
            return;
        }
        let Some(doc) = &self.doc else {
            return;
        };
        let result = match &target.edit {
            Some((line, original)) => doc.replace_remark(*line, original, text),
            None => doc.insert_remark(target.block, target.item, text),
        };
        let content = match result {
            Ok(content) => content,
            Err(e) => {
                self.notice = e;
                return;
            }
        };
        match self.write_doc(&content) {
            Ok(()) => {
                let done = if target.edit.is_some() {
                    "updated"
                } else {
                    "added"
                };
                self.close_popup(Id::Composer);
                self.target = None;
                self.draft = None;
                self.notice = format!("remark {done}: {}", short(text));
                self.reload_doc(true);
            }
            Err(e) => self.notice = format!("write failed: {e}"),
        }
    }

    fn submit_stored(&mut self, target: Target, text: &str) {
        if !self.stored_writable() {
            return;
        }
        let Some(id) = target.stored_id.clone() else {
            return;
        };
        let version = self.task_version(&id);
        if self.open_task_id() != Some(id.as_str()) {
            self.notice = "stored task changed — comment cancelled".to_string();
            return;
        }
        if self.remark_task(&id, version, &target, text) {
            self.close_popup(Id::Composer);
            self.target = None;
            self.draft = None;
        }
    }

    /// Enter on an empty comment: nothing is written and nothing is kept.
    fn discard_compose(&mut self) {
        if self.target.take().is_some() {
            self.close_popup(Id::Composer);
            self.notice = "comment cancelled".to_string();
        }
    }

    /// Esc closed the composer: the text is kept as a draft and reopens on
    /// the same target.
    fn cancel_compose(&mut self, text: &str) {
        let Some(target) = self.target.take() else {
            return;
        };
        self.draft = Some((target.span, text.to_string()));
        self.close_popup(Id::Composer);
        self.notice = "comment kept as draft — c reopens it".to_string();
    }

    /// Space on a stored task: toggle the picked list item's checkbox.
    fn tick_cursor(&mut self) {
        if !self.stored_task_open() {
            self.notice = "checkbox editing needs a stored task".to_string();
            return;
        }
        if !self.stored_writable() {
            return;
        }
        let selected = self.task_view().and_then(|view| {
            view.selected_checkbox().map(|checkbox| {
                (checkbox.section.clone(), checkbox.index, checkbox.checked)
            })
        });
        let Some((section, index, checked)) = selected else {
            self.notice = if self.view_in_item_mode() {
                "this item has no checkbox".to_string()
            } else {
                "→ picks an item to tick its checkbox".to_string()
            };
            return;
        };
        let Some(id) = self.open_task_id().map(str::to_string) else {
            return;
        };
        self.tick_task(&id, &section, index, checked);
    }

    /// `d` in the view: delete only the target's newest unanswered `^^^`,
    /// after a y/n prompt unless `[tui] confirm_delete = false`.
    fn start_delete(&mut self, block: usize, item: Option<usize>) {
        if self.stored_task_open() {
            self.start_stored_delete(block, item);
            return;
        }
        let Some(doc) = &self.doc else {
            return;
        };
        let Some(line) = doc.remark_line(block, item) else {
            self.notice = self.no_remark_notice(block, item, "delete");
            return;
        };
        let original = doc.lines[line - 1].clone();
        // Refusals (an answered remark) show before any prompt.
        if let Err(e) = doc.remove_remark(line, &original) {
            self.notice = e;
            return;
        }
        if self.confirm_delete {
            self.ask(Pending::Delete(line, original));
        } else {
            self.delete_remark(line, &original);
        }
    }

    fn start_stored_delete(&mut self, block: usize, item: Option<usize>) {
        if !self.stored_writable() {
            return;
        }
        let no_remark =
            || "no newest unanswered ^^^ remark here to delete".to_string();
        let target = self
            .task_view()
            .map(|view| {
                let doc = view.body_doc().ok_or_else(no_remark)?;
                let (block, item) = match doc.attached_to(block) {
                    Some(owner) if owner != block => (owner, None),
                    _ => (block, item),
                };
                let line = doc.remark_line(block, item).ok_or_else(no_remark)?;
                let original = doc.lines[line - 1].clone();
                let quote = doc.target_quote(block, item);
                doc.remove_remark(line, &original)?;
                Ok(Pending::DeleteStored {
                    id: view.task().ok_or_else(no_remark)?.id.clone(),
                    version: view.version(),
                    block,
                    item,
                    quote,
                    line,
                    original,
                })
            })
            .unwrap_or_else(|| Err(no_remark()));
        let target = match target {
            Ok(target) => target,
            Err(message) => {
                self.notice = message;
                return;
            }
        };
        if self.confirm_delete {
            self.ask(target);
        } else {
            self.delete_stored_remark(target);
        }
    }

    fn delete_stored_remark(&mut self, target: Pending) {
        let Pending::DeleteStored {
            id,
            block,
            item,
            quote,
            line,
            original,
            ..
        } = target
        else {
            return;
        };
        let version = self.task_version(&id);
        if self
            .draft
            .as_ref()
            .is_some_and(|(span, _)| *span == (line..=line))
        {
            self.draft = None;
        }
        self.send_store(Request::DeleteRemark {
            id: id.clone(),
            version,
            block,
            item,
            quote,
            line,
            original,
        });
    }

    fn delete_remark(&mut self, line: usize, original: &str) {
        let content = match self
            .doc
            .as_ref()
            .map(|doc| doc.remove_remark(line, original))
        {
            Some(Ok(content)) => content,
            Some(Err(e)) => {
                self.notice = e;
                return;
            }
            None => return,
        };
        match self.write_doc(&content) {
            Ok(()) => {
                // A draft for the deleted line went with it.
                if self
                    .draft
                    .as_ref()
                    .is_some_and(|(span, _)| *span == (line..=line))
                {
                    self.draft = None;
                }
                self.notice = "remark deleted".to_string();
                self.reload_doc(true);
            }
            Err(e) => self.notice = format!("write failed: {e}"),
        }
    }

    /// Why `d` found nothing: on a list whose items carry the remarks,
    /// point at item mode.
    fn no_remark_notice(
        &self,
        block: usize,
        item: Option<usize>,
        verb: &str,
    ) -> String {
        let items_have_remarks = item.is_none()
            && self.doc.as_ref().is_some_and(|doc| {
                matches!(
                    doc.blocks.get(block).map(|b| &b.md.kind),
                    Some(DocKind::List { items })
                        if items.iter().any(|it| !it.markers.is_empty())
                )
            });
        if items_have_remarks {
            format!("pick an item with → to {verb} its remark")
        } else {
            format!("no ^^^ remark here to {verb}")
        }
    }

    /// Write the open file, holding the project lock only for the write.
    fn write_doc(&self, content: &str) -> Result<(), Error> {
        let Some(doc) = &self.doc else {
            return Ok(());
        };
        if doc.kind == FileKind::Task {
            return Err(Error::Usage(
                "stored tasks are edited through the task store".to_string(),
            ));
        }
        let _lock = ProjectLock::acquire(&self.root)?;
        write_atomic(&doc.path, content)
    }

    /// `q`, or Esc with nowhere left to go: quit after a y/n prompt unless
    /// `[tui] confirm_quit = false`.
    fn start_quit(&mut self) {
        if self.confirm_quit {
            self.ask(Pending::Quit);
        } else {
            self.quit = true;
        }
    }

    /// Ask something: the question goes to the confirm popup, which takes
    /// the focus, and to the notice bar behind it.
    fn ask(&mut self, pending: Pending) {
        self.notice = ConfirmPopup::bar(&pending).0;
        self.open_popup(
            Id::Confirm,
            Box::new(ConfirmPopup::new(self.theme.clone())),
            ConfirmPopup::attributes(&pending),
        );
        self.pending = Some(pending);
    }

    /// The confirm popup was answered: apply or keep, then close it.
    fn confirmed(&mut self, yes: bool) {
        match (yes, self.pending.take()) {
            (true, Some(Pending::Delete(line, original))) => {
                self.delete_remark(line, &original)
            }
            (true, Some(target @ Pending::DeleteStored { .. })) => {
                self.delete_stored_remark(target)
            }
            (true, Some(Pending::Approve { id, version, .. })) => {
                self.send_store(Request::Approve { id, version });
            }
            (true, Some(Pending::DeleteTask { id, version, .. })) => {
                self.send_store(Request::DeleteTask { id, version });
            }
            (true, Some(Pending::Quit)) => self.quit = true,
            (
                false,
                Some(
                    Pending::Delete(..)
                    | Pending::DeleteStored { .. }
                    | Pending::DeleteTask { .. },
                ),
            ) => self.notice = "kept".to_string(),
            (false, Some(Pending::Approve { .. })) => {
                self.notice = "still a draft".to_string()
            }
            (false, Some(Pending::Quit)) => self.notice = "staying".to_string(),
            _ => {}
        }
        self.close_popup(Id::Confirm);
    }

    /// Live reload: the open file when its stamp changed, the browser list
    /// when a watched directory changed. True when anything was reloaded,
    /// so the event loop knows the screen needs a new frame.
    pub fn tick(&mut self) -> bool {
        self.tick_with(None)
    }

    /// The same reload tick with an in-memory client (behavior tests).
    #[cfg(test)]
    pub(crate) fn tick_with_client(&mut self, client: &impl TaskClient) -> bool {
        self.tick_with(Some(client))
    }

    fn tick_with(&mut self, client: Option<&dyn TaskClient>) -> bool {
        let mut changed = false;
        if self
            .store_result
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() >= STORE_RESULT)
        {
            self.store_result = None;
            changed = true;
        }
        changed |= self.poll_store();
        if self.reload_doc(false) {
            changed = true;
        }
        if self.browser.stale() {
            self.refresh_browser();
            changed = true;
        }
        // Startup refreshes explicitly; ticks wait for the first interval.
        if self
            .last_task_refresh
            .is_some_and(|_| self.task_refresh_due())
            && !self.store.busy()
        {
            changed |= match client {
                Some(client) => self.refresh_tasks_with(client),
                None => self.queue_task_refresh(),
            };
        }
        if self.mail_poll_due() && !self.store.mail_listing() {
            changed |= self.queue_mail_list();
        }
        changed
    }

    /// Read the Markdown list again without discarding the stored-task cache.
    pub fn refresh_browser(&mut self) {
        self.browser.reload_files(&self.root);
        self.sync_files();
    }

    /// Queue one startup/tick refresh. Sending only touches a channel; the
    /// worker owns the client, snapshot write, and open task's event fetch.
    fn queue_task_refresh(&mut self) -> bool {
        if !self.task_refresh_due() || self.store.busy() {
            return false;
        }
        self.queue_task_refresh_now()
    }

    fn queue_task_refresh_now(&mut self) -> bool {
        if self.store.busy() {
            return false;
        }
        self.last_task_refresh = Some(Instant::now());
        let open = self.open_task_id().map(|id| {
            let stored = self.stored.as_ref().filter(|view| view.task.id == id);
            let version = stored.and_then(|view| {
                self.events_fetched
                    .as_ref()
                    .filter(|(fetched_id, version)| {
                        fetched_id == id && *version == view.task.version
                    })
                    .map(|(_, version)| *version)
            });
            OpenRefresh {
                id: id.to_string(),
                version,
                events: stored.map_or_else(
                    || specdev_api::task::TaskEvents { events: Vec::new() },
                    |view| view.events.clone(),
                ),
            }
        });
        match self.store.send(Request::Refresh { open }) {
            Ok(_) => false,
            Err(message) => {
                self.store_error = message;
                true
            }
        }
    }

    /// Apply every result that arrived since the last UI tick.
    fn poll_store(&mut self) -> bool {
        let mut changed = false;
        if let Some(message) = self.store.take_failure() {
            self.store_error = message;
            self.pending_writes.clear();
            self.rebuild_stored_prediction();
            changed = true;
        }
        while let Some(response) = self.store.poll() {
            let response = match response {
                Response::MailList { result } => {
                    changed |= self.adopt_mail_list(result);
                    continue;
                }
                Response::MailThread {
                    id,
                    watch,
                    from_count,
                    result,
                } => {
                    changed |=
                        self.adopt_mail_thread(id, watch, from_count, result);
                    continue;
                }
                response => response,
            };
            changed = true;
            match response {
                Response::Refreshed {
                    snapshot,
                    open,
                    error,
                } => {
                    self.adopt_snapshot(snapshot);
                    if let Some(open) = open
                        && !self.pending_writes.iter().any(|pending| {
                            pending.request.task_id() == Some(open.task.id.as_str())
                        })
                        && self
                            .stored
                            .as_ref()
                            .is_none_or(|view| view.task.id == open.task.id)
                    {
                        self.adopt_stored_view(open, true);
                    }
                    self.set_store_error(error);
                }
                Response::Written {
                    id,
                    snapshot,
                    open,
                    error,
                    events_fetched,
                } => {
                    let approved = self.finish_pending(id).is_some_and(|request| {
                        matches!(request, Request::Approve { .. })
                    });
                    let approved = approved.then(|| open.task.id.clone());
                    self.adopt_snapshot(snapshot);
                    self.adopt_stored_view(open, events_fetched);
                    self.set_store_error(error);
                    if self.store_error.is_empty() {
                        // A recorded approval is a decision, not just a save.
                        match approved {
                            Some(id) => {
                                self.notice = format!(
                                    "{id} approved: the agent can now start it"
                                );
                            }
                            None => {
                                self.store_result =
                                    Some((Instant::now(), "saved".into()));
                            }
                        }
                    }
                }
                Response::Deleted {
                    id,
                    task_id,
                    snapshot,
                    error,
                } => {
                    self.finish_pending(id);
                    if self.open_task_id() == Some(task_id.as_str()) {
                        self.doc = None;
                        self.stored = None;
                        self.events_fetched = None;
                        self.target = None;
                        self.close_popup(Id::Composer);
                        self.ensure_doc_view();
                    }
                    self.adopt_snapshot(snapshot);
                    if self.doc.is_none() && self.pane == Id::View {
                        self.focus_pane(Id::Files);
                    }
                    self.notice = match error {
                        None => format!("task {task_id} deleted"),
                        Some(message) => format!(
                            "task {task_id} deleted; refresh failed: {message}"
                        ),
                    };
                    self.store_error.clear();
                }
                Response::Failed {
                    id,
                    message,
                    snapshot,
                    reloaded,
                } => {
                    self.finish_pending(id);
                    self.adopt_snapshot(snapshot);
                    if let Some(open) = reloaded {
                        self.adopt_stored_view(open, true);
                    }
                    if !message.starts_with("cancelled after an earlier write")
                        || self.store_error.is_empty()
                    {
                        self.store_error = message;
                    }
                    self.rebuild_stored_prediction();
                }
                Response::MailList { .. } | Response::MailThread { .. } => {
                    unreachable!("mail responses are handled before the match")
                }
            }
        }
        changed
    }

    /// Drop the queued write the worker answered, and return it.
    fn finish_pending(&mut self, id: u64) -> Option<Request> {
        let at = self
            .pending_writes
            .iter()
            .position(|pending| pending.id == id)?;
        Some(self.pending_writes.remove(at).request)
    }

    fn set_store_error(&mut self, error: Option<String>) {
        self.store_error = error.unwrap_or_default();
    }

    fn adopt_snapshot(&mut self, snapshot: Cache) {
        self.browser.replace_cache(snapshot);
        self.sync_files();
    }

    fn adopt_stored_view(&mut self, open: StoredView, events_fetched: bool) {
        let path = super::browser::task_path(&open.task.id);
        let is_open = self.doc.as_ref().is_some_and(|doc| doc.path == path);
        let previous = self
            .stored
            .as_ref()
            .filter(|view| view.task.id == open.task.id);
        let open = if events_fetched {
            open
        } else {
            StoredView {
                events: previous
                    .map_or(open.events.clone(), |view| view.events.clone()),
                ..open
            }
        };
        if is_open
            || self
                .stored
                .as_ref()
                .is_none_or(|view| view.task.id == open.task.id)
        {
            self.stored = Some(open.clone());
            self.events_fetched =
                events_fetched.then(|| (open.task.id.clone(), open.task.version));
        }
        if is_open {
            self.doc = Some(Doc::from_task(&open.task));
            self.open_stored_view(open.task, open.events.events, false);
            self.rebuild_stored_prediction();
        }
    }

    fn open_task_id(&self) -> Option<&str> {
        let doc = self.doc.as_ref()?;
        (doc.kind == FileKind::Task)
            .then_some(doc.path.to_str())
            .flatten()
            .and_then(|path| path.strip_prefix(TASK_KEY_PREFIX))
    }

    /// Refresh with a supplied client; errors only change the stale marker.
    pub(crate) fn refresh_tasks_with(
        &mut self,
        client: &(impl TaskClient + ?Sized),
    ) -> bool {
        self.last_task_refresh = Some(Instant::now());
        self.browser.refresh_tasks(client);
        self.refresh_open_task();
        self.sync_files();
        true
    }

    fn task_refresh_due(&self) -> bool {
        self.last_task_refresh
            .as_ref()
            .is_none_or(|at| at.elapsed() >= TASK_REFRESH)
    }

    /// Keep an open task in step with a refresh without moving its cursor.
    fn refresh_open_task(&mut self) {
        let Some(path) = self
            .doc
            .as_ref()
            .filter(|doc| doc.kind == FileKind::Task)
            .map(|doc| doc.path.clone())
        else {
            return;
        };
        let Some(task) = self.browser.task(&path).cloned() else {
            return;
        };
        if self
            .pending_writes
            .iter()
            .any(|pending| pending.request.task_id() == Some(task.id.as_str()))
        {
            return;
        }
        let events = self
            .stored
            .as_ref()
            .filter(|view| view.task.id == task.id)
            .map(|view| view.events.clone())
            .unwrap_or_else(|| specdev_api::task::TaskEvents {
                events: Vec::new(),
            });
        self.doc = Some(Doc::from_task(&task));
        self.stored = Some(StoredView {
            task: task.clone(),
            events: events.clone(),
        });
        self.open_stored_view(task, events.events, false);
    }

    /// Reload the open file when its stamp changed, or on `force` after the
    /// model wrote it. True when the file was reloaded or closed.
    fn reload_doc(&mut self, force: bool) -> bool {
        let Some(doc) = &self.doc else {
            return false;
        };
        if doc.kind == FileKind::Task {
            return false;
        }
        let changed = std::fs::metadata(&doc.path)
            .map(|m| stamp(&m) != doc.stamp)
            .unwrap_or(true);
        if !changed && !force {
            return false;
        }
        let path = doc.path.clone();
        match Doc::open(&path) {
            Ok(new) => {
                self.retarget(&new);
                if self.target.is_none() && changed && !force {
                    self.notice = "file changed on disk — reloaded".to_string();
                }
                self.doc = Some(new);
                self.push_doc(false);
            }
            Err(_) => {
                self.notice = "file disappeared — closed".to_string();
                self.doc = None;
                self.target = None;
                self.close_popup(Id::Composer);
                if let Some(view) = self.view_mut() {
                    view.clear();
                }
            }
        }
        true
    }

    /// After a reload, find the open comment's target again. It must survive
    /// as the same source lines, or the comment is aimed at stale content:
    /// cancel rather than misplace it.
    fn retarget(&mut self, new: &Doc) {
        let Some(target) = &mut self.target else {
            return;
        };
        // An edit holds while its line still reads the same.
        let found = match &target.edit {
            Some((line, original)) => (new.lines.get(line - 1) == Some(original))
                .then_some((target.block, target.item)),
            None => match target.item {
                // An item target: any list item with the same span.
                Some(_) => (0..new.blocks.len()).find_map(|b| {
                    let DocKind::List { items } = &new.blocks[b].md.kind else {
                        return None;
                    };
                    items
                        .iter()
                        .position(|it| (it.line..=it.end) == target.span)
                        .map(|i| (b, Some(i)))
                }),
                None => new
                    .blocks
                    .iter()
                    .position(|b| b.md.lines == target.span)
                    .map(|b| (b, None)),
            },
        };
        match found {
            Some((block, item)) => {
                target.block = block;
                target.item = item;
            }
            None => {
                self.target = None;
                self.draft = None;
                self.close_popup(Id::Composer);
                self.notice =
                    "target block changed on disk — comment cancelled".to_string();
            }
        }
    }

    /// The main loop: draw when something changed, take the keys that came
    /// in `POLL`, reload, until `quit`. Keys arrive on the main thread and go
    /// through `handle`. An idle loop writes nothing to the terminal.
    pub fn event_loop(&mut self, terminal: &mut Term) -> Result<(), Error> {
        let mut dirty = true;
        self.queue_task_refresh();
        self.queue_mail_list();
        loop {
            if dirty {
                draw_frame(terminal, |f| self.draw(f))?;
                dirty = false;
            }
            if xterm::poll(POLL).map_err(Error::from)? {
                let ev = xterm::read().map_err(Error::from)?;
                self.handle(&to_event(ev));
                dirty = true;
            }
            dirty |= self.tick();
            if self.quit {
                return Ok(());
            }
        }
    }
}

/// One contiguous source-line change, used to carry muted-line markers through
/// later queued insertions and deletions.
struct BodyChange {
    at: usize,
    removed: usize,
    inserted: usize,
}

impl BodyChange {
    fn advance(&self, muted: &mut Vec<usize>) {
        for line in &mut *muted {
            let index = line.saturating_sub(1);
            *line = if index >= self.at + self.removed {
                index + self.inserted + 1
            } else if index < self.at {
                index + 1
            } else {
                0
            };
        }
        muted.retain(|line| *line > 0);
        muted.extend(self.at + 1..=self.at + self.inserted);
    }
}

fn body_change(before: &str, after: &str) -> Option<BodyChange> {
    let before: Vec<_> = before.lines().collect();
    let after: Vec<_> = after.lines().collect();
    let prefix = before
        .iter()
        .zip(&after)
        .take_while(|(left, right)| left == right)
        .count();
    let suffix = before[prefix..]
        .iter()
        .rev()
        .zip(after[prefix..].iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    let removed = before.len() - prefix - suffix;
    let inserted = after.len() - prefix - suffix;
    (removed > 0 || inserted > 0).then_some(BodyChange {
        at: prefix,
        removed,
        inserted,
    })
}

/// The terminal the TUI draws on: stdout behind a buffer big enough for a
/// whole frame. Plain `Stdout` flushes every 1 KiB, so a frame would reach
/// the terminal in pieces and could show half-drawn.
pub type Term = Terminal<CrosstermBackend<BufWriter<Stdout>>>;

/// Room for a full frame of a large terminal, colors included.
const FRAME_BUFFER: usize = 256 * 1024;

/// One frame as a synchronized update: a terminal that supports it (mode
/// 2026) shows the frame, and a resize's clear before it, all at once.
/// Others ignore the markers.
fn draw_frame(
    terminal: &mut Term,
    render: impl FnOnce(&mut Frame),
) -> Result<(), Error> {
    queue!(terminal.backend_mut(), BeginSynchronizedUpdate).map_err(Error::from)?;
    terminal.draw(render).map_err(Error::from)?;
    execute!(terminal.backend_mut(), EndSynchronizedUpdate).map_err(Error::from)?;
    Ok(())
}

/// `specdev tui`: the model on the terminal until it quits. This is what
/// `tui::run` starts.
pub fn run(root: &Path) -> Result<(), Error> {
    let mut model = Model::new(root)?;
    // `init` sets raw mode, the alternate screen, and the panic hook that
    // restores them; the frames go through our buffered terminal instead.
    drop(tuirealm::ratatui::init());
    let backend = CrosstermBackend::new(BufWriter::with_capacity(
        FRAME_BUFFER,
        std::io::stdout(),
    ));
    let mut terminal = match Terminal::new(backend) {
        Ok(terminal) => terminal,
        Err(e) => {
            tuirealm::ratatui::restore();
            return Err(Error::from(e));
        }
    };
    let result = model.event_loop(&mut terminal);
    tuirealm::ratatui::restore();
    result
}

/// A crossterm event as the components take it. tuirealm's own conversion
/// keeps presses only; here a held key repeats too.
pub fn to_event(ev: XtermEvent) -> Event<NoUserEvent> {
    match ev {
        XtermEvent::Key(key)
            if matches!(
                key.kind,
                XtermKeyEventKind::Press | XtermKeyEventKind::Repeat
            ) =>
        {
            Event::Keyboard(KeyEvent {
                code: key.code.into(),
                modifiers: key.modifiers.into(),
            })
        }
        other => other.into(),
    }
}

/// Ctrl-C and Ctrl-D quit at once, through a pending prompt too. Every other
/// key reads as its plain letter, modifiers included, as it always did. A
/// component that keeps the chord does not call this: the composer's editor
/// ignores it, and the help closes on any key.
pub(super) fn quit_now(key: KeyEvent) -> Option<Msg> {
    (key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, Key::Char('c' | 'd')))
    .then_some(Msg::QuitNow)
}

/// Pane frame: the focused pane gets a thick accent border and a bold title.
pub(super) fn pane_block<'a>(
    title: impl Into<Line<'a>>,
    focused: bool,
    theme: &Theme,
) -> Block<'a> {
    if focused {
        Block::bordered()
            .border_type(BorderType::Thick)
            .border_style(theme.dialog)
            .title(title)
            .title_style(theme.dialog.bold())
    } else {
        Block::bordered()
            .border_style(theme.border)
            .title(title)
            .title_style(theme.muted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tuirealm::component::Component;
    use tuirealm::ratatui::Terminal;
    use tuirealm::ratatui::backend::TestBackend;
    use tuirealm::ratatui::buffer::Buffer;
    use tuirealm::ratatui::crossterm::event::{
        KeyCode, KeyEvent as XtermKeyEvent, KeyModifiers as XtermKeyModifiers,
    };
    use tuirealm::state::{State, StateValue};

    /// The notice bar's hints, one per state of the panes.
    const WORK_PREFIX: &str = "work · Tab: mail · ";
    const FILES_HINT: &str = "work · Tab: mail · ↑↓ file · PgUp/PgDn page · → view · [ ] group · r/s · q quit · ? help";
    const BLOCK_HINT: &str = "work · Tab: mail · ↑↓ block · PgUp/PgDn page · → list items · ← files · Enter/e thread · c comment · d delete remark · q quit";
    const ITEM_HINT: &str = "work · Tab: mail · ↑↓ item · Enter/e thread · c comment item · d delete remark · ← or Esc leave list · q quit";

    /// A hint without the screen label in front of it.
    fn hint(text: &str) -> &str {
        text.strip_prefix(WORK_PREFIX).unwrap_or(text)
    }

    /// What a notice bar with a notice and a hint shows.
    fn notice_bar(notice: &str, hint_text: &str) -> String {
        format!("{WORK_PREFIX}{notice}  — {}", hint(hint_text))
    }

    /// Wide enough for every hint behind a notice, tall enough for a page.
    const WIDTH: u16 = 240;
    /// Tall enough for a page, and for the help box (29 rows) to leave the
    /// notice bar visible.
    const HEIGHT: u16 = 30;
    /// Rows visible in each pane: the screen minus the notice bar and the
    /// pane's own borders. PageUp/PageDown move by this many.
    const ROWS: usize = HEIGHT as usize - 3;

    /// A scratch project: `specs/` with `tracks/`, holding these files.
    struct Project {
        dir: tempfile::TempDir,
    }

    impl Project {
        fn new(files: &[(&str, &str)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("specs/tracks")).unwrap();
            for (path, content) in files {
                std::fs::write(dir.path().join(path), content).unwrap();
            }
            Self { dir }
        }

        fn write(&self, path: &str, content: &str) {
            std::fs::write(self.dir.path().join(path), content).unwrap();
        }

        fn read(&self, path: &str) -> String {
            std::fs::read_to_string(self.dir.path().join(path)).unwrap()
        }

        fn path(&self, path: &str) -> PathBuf {
            self.dir.path().join(path)
        }
    }

    /// The model on `project`, as `specdev tui` starts it.
    fn model_on(project: &Project) -> Model {
        Model::new(project.dir.path()).expect("a specs project")
    }

    /// A project holding these files, and the model on it.
    fn start(files: &[(&str, &str)]) -> (Project, Model) {
        let project = Project::new(files);
        let model = model_on(&project);
        (project, model)
    }

    /// A project holding one file, `specs/ctx.md`, and the model on it.
    fn on(content: &str) -> (Project, Model) {
        start(&[("specs/ctx.md", content)])
    }

    /// One stored task, enough for the files list to show a Tasks group.
    fn stored_task() -> specdev_api::task::Task {
        use specdev_api::task::{Kind, Priority, Risk, Stage, Task};
        Task {
            id: "k7f3".into(),
            project: "specdev".into(),
            slug: Some("show-stored-tasks".into()),
            title: "Show stored tasks".into(),
            kind: Kind::Feature,
            status: Status::InProgress,
            stage: Some(Stage::Implement),
            priority: Priority::P1,
            risk: Risk::NeedsApproval,
            grade: None,
            labels: Vec::new(),
            assignee: None,
            parent: None,
            source: None,
            scope: Vec::new(),
            body: "## Plan\n\n- [ ] one\n- [ ] two\n".into(),
            goal: "List cached work.".into(),
            plan: "Render the fields.".into(),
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

    /// A project with one spec file and one cached stored task.
    fn with_task() -> (Project, Model) {
        let project = Project::new(&[("specs/ctx.md", "para\n")]);
        let api_project = crate::calllog::project(project.dir.path());
        let cache_dir = project.dir.path().join("cache");
        let mut cache = Cache::load_from(api_project, &cache_dir);
        cache.tasks = vec![stored_task()];
        cache.stale = false;
        let browser = Browser::with_cache(project.dir.path(), cache);
        let model = Model::with_browser(project.dir.path(), browser)
            .expect("a specs project");
        (project, model)
    }

    fn press(code: KeyCode) -> Event<NoUserEvent> {
        to_event(XtermEvent::Key(XtermKeyEvent::new(
            code,
            XtermKeyModifiers::NONE,
        )))
    }

    fn ctrl(c: char) -> Event<NoUserEvent> {
        to_event(XtermEvent::Key(XtermKeyEvent::new(
            KeyCode::Char(c),
            XtermKeyModifiers::CONTROL,
        )))
    }

    /// One key, as the event loop delivers it: against the last frame, so
    /// paging reads the sizes the screen has now.
    fn key(model: &mut Model, code: KeyCode) {
        draw(model);
        model.handle(&press(code));
    }

    /// A Ctrl chord, drawn first like `key`.
    fn ctrl_key(model: &mut Model, c: char) {
        draw(model);
        model.handle(&ctrl(c));
    }

    /// Text typed into the composer.
    fn type_text(model: &mut Model, text: &str) {
        for c in text.chars() {
            key(model, KeyCode::Char(c));
        }
    }

    fn focus(model: &Model) -> Option<Id> {
        model.app.focus().copied()
    }

    fn draw(model: &mut Model) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
        terminal.draw(|f| model.draw(f)).unwrap();
        terminal.backend().buffer().clone()
    }

    /// The screen's rows, trailing blanks trimmed.
    fn rows(buffer: &Buffer) -> Vec<String> {
        (0..HEIGHT)
            .map(|y| {
                (0..WIDTH)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    fn screen(model: &mut Model) -> String {
        rows(&draw(model)).join("\n")
    }

    /// The notice bar (the last row): the hint, with the notice in front of
    /// it when there is one.
    fn bar(model: &mut Model) -> String {
        rows(&draw(model)).pop().unwrap()
    }

    /// What follows `marker` on the first row that shows it, up to the
    /// border that ends its pane or box.
    fn after(model: &mut Model, marker: &str) -> String {
        rows(&draw(model))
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

    /// The files row under the cursor, without its `▶` pointer.
    fn pointed(model: &mut Model) -> String {
        after(model, "▶ ")
    }

    /// The text in the composer's input (its first row, after the `›`).
    fn typed(model: &mut Model) -> String {
        after(model, "› ")
    }

    /// The view's cursor frames: thick top-left corners in the selection
    /// color, by position. None while the files pane has the focus.
    fn cursors(model: &Model, buffer: &Buffer) -> Vec<(u16, u16)> {
        let accent = model.theme.selection.fg;
        (0..HEIGHT)
            .filter_map(|y| {
                (0..WIDTH)
                    .find(|&x| {
                        let cell = &buffer[(x, y)];
                        cell.symbol() == "┏" && Some(cell.fg) == accent
                    })
                    .map(|x| (x, y))
            })
            .collect()
    }

    /// The text inside the view's cursor frame: the selected block, or in
    /// item mode the picked item with its remarks.
    fn framed(model: &mut Model) -> String {
        let buffer = draw(model);
        let Some(&(left, top)) = cursors(model, &buffer).first() else {
            return String::new();
        };
        let right = (left + 1..WIDTH)
            .find(|&x| buffer[(x, top)].symbol() == "┓")
            .unwrap_or(WIDTH - 1);
        let bottom = (top + 1..HEIGHT)
            .find(|&y| buffer[(left, y)].symbol() == "┗")
            .unwrap_or(HEIGHT - 1);
        (top + 1..bottom)
            .map(|y| {
                (left + 1..right)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim()
                    .to_string()
            })
            .filter(|row| !row.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn opens_on_the_first_file_with_the_files_focused() {
        let (project, mut model) = start(&[
            ("specs/ctx.md", "# Current Task Context: x\n\na paragraph\n"),
            ("specs/overview.md", "Overview text\n"),
        ]);
        assert_eq!(focus(&model), Some(Id::Files));
        assert_eq!(
            model.doc.as_ref().map(|d| d.path.clone()),
            Some(project.path("specs/ctx.md"))
        );
        assert_eq!(model.view().unwrap().target(), Some((0, None)));
        for popup in [
            Id::Composer,
            Id::Help,
            Id::Legend,
            Id::Themes,
            Id::Palette,
            Id::Stats,
            Id::Confirm,
        ] {
            assert!(!model.app.mounted(&popup));
        }
        let text = screen(&mut model);
        assert!(text.starts_with("┏ files "), "{text}");
        assert!(text.contains("a paragraph"), "previewed without a keypress");
        assert_eq!(bar(&mut model), FILES_HINT);
        // Without a specs directory there is nothing to show.
        let bare = tempfile::tempdir().unwrap();
        assert!(Model::new(bare.path()).is_err());
    }

    #[test]
    fn arrows_walk_between_the_panes() {
        let (_project, mut model) = on("para\n\n- one\n");
        key(&mut model, KeyCode::Left);
        assert_eq!(
            focus(&model),
            Some(Id::Files),
            "← in the files pane goes nowhere"
        );
        for code in [
            KeyCode::Right,
            KeyCode::Enter,
            KeyCode::Char('g'),
            KeyCode::Char('l'),
        ] {
            key(&mut model, code);
            assert_eq!(focus(&model), Some(Id::View), "{code:?}");
            key(&mut model, KeyCode::Left);
            assert_eq!(focus(&model), Some(Id::Files), "← in the view goes back");
        }

        // A file that cannot be read opens nothing: → has nowhere to go;
        // Esc on the files pane asks to quit.
        let project = Project::new(&[]);
        std::fs::write(project.path("specs/bad.md"), [0xff, 0xfe]).unwrap();
        let mut model = model_on(&project);
        assert!(model.doc.is_none());
        assert!(
            model.notice.starts_with("cannot open bad: "),
            "{}",
            model.notice
        );
        key(&mut model, KeyCode::Right);
        assert_eq!(focus(&model), Some(Id::Files));
        key(&mut model, KeyCode::Esc);
        assert_eq!(focus(&model), Some(Id::Confirm));
    }

    #[test]
    fn jump_keys_work_from_either_pane() {
        let (_project, mut model) = start(&[
            (
                "specs/tracks/alpha.md",
                "# Track: alpha\n\n## Goal\n\nShip it.\n",
            ),
            ("specs/ctx.md", "para\n"),
        ]);
        assert_eq!(pointed(&mut model), "alpha");
        key(&mut model, KeyCode::Char('s'));
        assert_eq!(pointed(&mut model), "ctx");
        // From the view: the jump lands back in the files pane.
        key(&mut model, KeyCode::Right);
        assert_eq!(bar(&mut model), BLOCK_HINT);
        key(&mut model, KeyCode::Char('r'));
        assert_eq!(pointed(&mut model), "alpha");
        assert_eq!(
            (focus(&model), bar(&mut model)),
            (Some(Id::Files), FILES_HINT.to_string())
        );
        // `[` and `]` go to the previous and the next group, and stop at the ends.
        key(&mut model, KeyCode::Char(']'));
        assert_eq!(pointed(&mut model), "ctx");
        key(&mut model, KeyCode::Char(']'));
        assert_eq!(pointed(&mut model), "ctx", "no group after specs");
        key(&mut model, KeyCode::Char('['));
        key(&mut model, KeyCode::Char('['));
        key(&mut model, KeyCode::Char('['));
        assert_eq!(pointed(&mut model), "alpha", "no group before the first");

        // No such group: a notice, and the cursor keeps its file.
        let (_project, mut model) = on("para\n");
        key(&mut model, KeyCode::Char('r'));
        assert_eq!(bar(&mut model), notice_bar("no tracks files", FILES_HINT));
        assert_eq!(pointed(&mut model), "ctx");
    }

    #[test]
    fn esc_leaves_the_list_then_the_view_then_asks() {
        let (project, mut model) = on("- one\n- two\n\ntail\n");
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Char('>'));
        assert_eq!(bar(&mut model), ITEM_HINT);
        // The first Esc leaves the list, the second goes back to files, and
        // only the third asks.
        key(&mut model, KeyCode::Esc);
        assert!(!model.view().unwrap().in_item_mode());
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(focus(&model), Some(Id::View));
        assert_eq!(bar(&mut model), BLOCK_HINT);
        key(&mut model, KeyCode::Esc);
        assert_eq!(focus(&model), Some(Id::Files));
        assert!(!model.app.mounted(&Id::Confirm));
        key(&mut model, KeyCode::Esc);
        assert_eq!(focus(&model), Some(Id::Confirm));
        assert_eq!(
            bar(&mut model),
            "work · Tab: mail · quit? y / n  — y quit · n or Esc stays"
        );
        // While the box is open only its keys count.
        key(&mut model, KeyCode::Char('j'));
        assert_eq!(focus(&model), Some(Id::Confirm));
        key(&mut model, KeyCode::Char('n'));
        assert!(!model.app.mounted(&Id::Confirm));
        assert!(!model.quit);
        assert_eq!(
            (focus(&model), model.notice.as_str()),
            (Some(Id::Files), "staying")
        );
        // `q` asks the same, and `y` quits.
        key(&mut model, KeyCode::Char('q'));
        key(&mut model, KeyCode::Char('y'));
        assert!(model.quit);
        assert_eq!(project.read("specs/ctx.md"), "- one\n- two\n\ntail\n");
    }

    #[test]
    fn ctrl_c_quits_through_a_prompt_but_not_the_composer_or_the_help() {
        let (_project, mut model) = on("para\n");
        key(&mut model, KeyCode::Char('q'));
        assert_eq!(focus(&model), Some(Id::Confirm));
        draw(&mut model);
        model.handle(&ctrl('c'));
        assert!(model.quit);

        // The help: the key only closes it.
        let (_project, mut model) = on("para\n");
        key(&mut model, KeyCode::Char('?'));
        assert_eq!(focus(&model), Some(Id::Help));
        draw(&mut model);
        model.handle(&ctrl('d'));
        assert!(!model.quit);
        assert!(!model.app.mounted(&Id::Help));
        assert_eq!(focus(&model), Some(Id::Files));

        // The composer: its editor ignores the chord, and the comment stays open.
        key(&mut model, KeyCode::Char('c'));
        assert_eq!(focus(&model), Some(Id::Composer));
        draw(&mut model);
        model.handle(&ctrl('c'));
        assert!(!model.quit);
        assert!(model.app.mounted(&Id::Composer));

        // In a pane, Ctrl-D quits at once too.
        model.update(Msg::Discard);
        draw(&mut model);
        model.handle(&ctrl('d'));
        assert!(model.quit);
    }

    #[test]
    fn a_comment_goes_through_the_composer() {
        let (project, mut model) = on("para one\n\npara two\n");
        // `c` from the files pane: the view takes the focus, and the composer
        // opens on its first block.
        key(&mut model, KeyCode::Char('c'));
        assert_eq!(focus(&model), Some(Id::Composer));
        let text = screen(&mut model);
        assert!(text.contains("┏ comment "), "{text}");
        assert!(text.contains("│ para one"), "the quote: {text}");
        assert_eq!(typed(&mut model), "");
        assert_eq!(
            bar(&mut model),
            "work · Tab: mail · Enter add · Esc keeps the draft"
        );
        type_text(&mut model, "check this");
        assert_eq!(typed(&mut model), "check this");
        // Esc closes the composer and writes nothing.
        key(&mut model, KeyCode::Esc);
        assert!(!model.app.mounted(&Id::Composer));
        assert_eq!(focus(&model), Some(Id::View));
        assert_eq!(project.read("specs/ctx.md"), "para one\n\npara two\n");
        assert_eq!(
            bar(&mut model),
            notice_bar("comment kept as draft — c reopens it", BLOCK_HINT)
        );
        // Away and back: `c` on the same block restores the text.
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Up);
        key(&mut model, KeyCode::Char('c'));
        assert_eq!(typed(&mut model), "check this");
        key(&mut model, KeyCode::Esc);
        // Another block starts fresh, and spends the draft.
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Char('c'));
        assert_eq!(typed(&mut model), "");
        // Enter with nothing typed cancels: nothing is written, nothing is kept.
        key(&mut model, KeyCode::Enter);
        assert!(!model.app.mounted(&Id::Composer));
        assert_eq!(focus(&model), Some(Id::View));
        assert_eq!(bar(&mut model), notice_bar("comment cancelled", BLOCK_HINT));
        assert_eq!(project.read("specs/ctx.md"), "para one\n\npara two\n");
        key(&mut model, KeyCode::Up);
        key(&mut model, KeyCode::Char('c'));
        assert_eq!(typed(&mut model), "", "the draft went with the other block");
        // Enter writes the remark under the block, between blank lines.
        type_text(&mut model, "note");
        key(&mut model, KeyCode::Enter);
        assert_eq!(
            project.read("specs/ctx.md"),
            "para one\n\n^^^ note\n\npara two\n"
        );
        assert!(!model.app.mounted(&Id::Composer));
        assert_eq!(focus(&model), Some(Id::View));
        assert_eq!(
            bar(&mut model),
            notice_bar("remark added: note", BLOCK_HINT)
        );
        assert_eq!(framed(&mut model), "para one", "the cursor keeps its block");

        // A target that may not carry a remark says so, and opens nothing.
        let (_project, mut model) = start(&[(
            "specs/example.md",
            "---\nkey: value\n---\n# Example\n\npara\n",
        )]);
        key(&mut model, KeyCode::Char('c'));
        assert_eq!(focus(&model), Some(Id::View));
        assert!(!model.app.mounted(&Id::Composer));
        assert_eq!(
            bar(&mut model),
            notice_bar("frontmatter is specdev-owned", BLOCK_HINT)
        );
    }

    #[test]
    fn enter_and_e_reword_while_c_adds_a_new_remark() {
        let (project, mut model) =
            on("para\n\n^^^ old note\n\n- one\n  ^^^ item note\n");
        key(&mut model, KeyCode::Char('e'));
        assert_eq!(focus(&model), Some(Id::Composer));
        assert!(screen(&mut model).contains("┏ edit remark "));
        assert_eq!(typed(&mut model), "old note");
        assert_eq!(
            bar(&mut model),
            "work · Tab: mail · Enter save · Esc keeps the draft"
        );
        type_text(&mut model, " plus");
        key(&mut model, KeyCode::Enter);
        assert_eq!(
            project.read("specs/ctx.md"),
            "para\n\n^^^ old note plus\n\n- one\n  ^^^ item note\n"
        );
        assert_eq!(
            bar(&mut model),
            notice_bar("remark updated: old note plus", BLOCK_HINT)
        );
        assert_eq!(framed(&mut model), "para");
        // On the remark block itself, Enter edits it, quoting the block above.
        key(&mut model, KeyCode::Down);
        assert_eq!(framed(&mut model), "^^^ old note plus");
        key(&mut model, KeyCode::Enter);
        assert!(screen(&mut model).contains("┏ edit remark "));
        assert!(screen(&mut model).contains("│ para"));
        key(&mut model, KeyCode::Esc);
        // `c` adds a distinct remark even while one is open.
        key(&mut model, KeyCode::Char('c'));
        assert!(screen(&mut model).contains("┏ comment "));
        assert_eq!(typed(&mut model), "");
        key(&mut model, KeyCode::Esc);
        // In item mode, `e` edits the item's remark.
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Char('>'));
        key(&mut model, KeyCode::Char('e'));
        assert!(screen(&mut model).contains("┏ edit remark "));
        assert!(screen(&mut model).contains("│ one"));
        assert_eq!(typed(&mut model), "item note");
        key(&mut model, KeyCode::Esc);
        // Off the items, Enter/`e` composes on the list itself.
        key(&mut model, KeyCode::Char('<'));
        key(&mut model, KeyCode::Char('e'));
        assert!(model.app.mounted(&Id::Composer));
        assert_eq!(typed(&mut model), "");
        key(&mut model, KeyCode::Esc);
        assert_eq!(
            project.read("specs/ctx.md"),
            "para\n\n^^^ old note plus\n\n- one\n  ^^^ item note\n"
        );
    }

    #[test]
    fn delete_asks_first_and_only_y_deletes() {
        let original = "- one\n  ^^^ first\n  ^^^ second\n- two\n";
        let (project, mut model) = on(original);
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Char('>'));
        key(&mut model, KeyCode::Char('d'));
        assert!(screen(&mut model).contains("╭ delete remark "));
        assert_eq!(
            bar(&mut model),
            notice_bar("delete \"^^^ second\"?", "y delete · n or Esc keeps it")
        );
        // While the box is open only its keys count: the cursor under it
        // stays put, framed as it was.
        assert_eq!(framed(&mut model), "- one\n^^^ first\n^^^ second");
        key(&mut model, KeyCode::Char('j'));
        assert!(model.app.mounted(&Id::Confirm));
        key(&mut model, KeyCode::Char('n'));
        assert_eq!(bar(&mut model), notice_bar("kept", ITEM_HINT));
        key(&mut model, KeyCode::Char('d'));
        key(&mut model, KeyCode::Esc);
        assert_eq!(bar(&mut model), notice_bar("kept", ITEM_HINT));
        assert_eq!(project.read("specs/ctx.md"), original);
        // `y` deletes the last remark; again, the next one.
        key(&mut model, KeyCode::Char('d'));
        key(&mut model, KeyCode::Char('y'));
        assert_eq!(project.read("specs/ctx.md"), "- one\n  ^^^ first\n- two\n");
        assert_eq!(bar(&mut model), notice_bar("remark deleted", ITEM_HINT));
        assert_eq!(framed(&mut model), "- one\n^^^ first");
        key(&mut model, KeyCode::Char('d'));
        key(&mut model, KeyCode::Char('y'));
        assert_eq!(project.read("specs/ctx.md"), "- one\n- two\n");
        key(&mut model, KeyCode::Char('d'));
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(
            bar(&mut model),
            notice_bar("no ^^^ remark here to delete", ITEM_HINT)
        );

        // Off by configuration: deleted at once, with no box.
        let (project, mut model) = start(&[
            ("specdev.toml", "[tui]\nconfirm_delete = false\n"),
            ("specs/ctx.md", "para\n\n^^^ gone\n\nnext\n"),
        ]);
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Char('d'));
        assert_eq!(project.read("specs/ctx.md"), "para\n\nnext\n");
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(bar(&mut model), notice_bar("remark deleted", BLOCK_HINT));

        // Refused before any prompt: an answered remark stays.
        let answered = "para\n\n^^^ asked\n&&& answered\n\nnext\n";
        let (project, mut model) = on(answered);
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Char('d'));
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(
            model.notice,
            "answered remarks stay; add a follow-up, or let the agent compress the dialogue"
        );
        assert_eq!(project.read("specs/ctx.md"), answered);

        // A list whose items carry the remarks points at item mode.
        let (_project, mut model) = on("- one\n  ^^^ item note\n- two\n");
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Char('d'));
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(
            bar(&mut model),
            notice_bar("pick an item with → to delete its remark", BLOCK_HINT)
        );
    }

    #[test]
    fn help_opens_over_the_panes_and_any_key_closes_it() {
        let (_project, mut model) = on("para\n\n- one\n");
        key(&mut model, KeyCode::Char('?'));
        assert_eq!(focus(&model), Some(Id::Help));
        assert!(screen(&mut model).contains("┏ help "));
        assert_eq!(
            bar(&mut model),
            FILES_HINT,
            "the pane's hint stays under the box"
        );
        // Any key closes it, and does only that.
        key(&mut model, KeyCode::Char('c'));
        assert!(!model.app.mounted(&Id::Help));
        assert!(!model.app.mounted(&Id::Composer));
        assert_eq!(focus(&model), Some(Id::Files));
        // From the view in item mode: it closes back onto the same state.
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Char('>'));
        key(&mut model, KeyCode::Char('?'));
        assert_eq!(bar(&mut model), ITEM_HINT);
        key(&mut model, KeyCode::Esc);
        assert!(!model.app.mounted(&Id::Help));
        assert!(!model.quit);
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(focus(&model), Some(Id::View));
        assert_eq!(framed(&mut model), "- one");
    }

    #[test]
    fn the_legend_opens_over_the_panes_and_any_key_closes_it() {
        let (_project, mut model) = on("para\n\n- one\n");
        // `L` is the legend; the plain `l` still goes to the view.
        key(&mut model, KeyCode::Char('L'));
        assert_eq!(focus(&model), Some(Id::Legend));
        let text = screen(&mut model);
        assert!(text.contains("┏ legend "), "{text}");
        assert!(text.contains("task icons"), "{text}");
        assert_eq!(
            bar(&mut model),
            FILES_HINT,
            "the pane's hint stays under the box"
        );
        // Any key closes it, and does only that.
        key(&mut model, KeyCode::Char('c'));
        assert!(!model.app.mounted(&Id::Legend));
        assert!(!model.app.mounted(&Id::Composer));
        assert_eq!(focus(&model), Some(Id::Files));
        assert!(!model.quit);
        // From the view, in item mode: it closes back onto the same state.
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Char('>'));
        key(&mut model, KeyCode::Char('L'));
        assert_eq!(focus(&model), Some(Id::Legend));
        assert_eq!(bar(&mut model), ITEM_HINT);
        key(&mut model, KeyCode::Char('q'));
        assert!(!model.app.mounted(&Id::Legend));
        assert!(
            !model.quit,
            "`q` on the legend closes it, and quits nothing"
        );
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(focus(&model), Some(Id::View));
        assert_eq!(framed(&mut model), "- one");
    }

    #[test]
    fn command_palette_opens_the_theme_picker_and_keeps_the_choice() {
        let (_project, mut model) = on("para\n");
        assert_eq!(model.theme_name, "default");
        let default_selection = model.theme.selection.fg;
        let files_cursor = pointed(&mut model);

        // Ctrl+P opens the palette; typing filters it to the theme entry.
        ctrl_key(&mut model, 'p');
        assert_eq!(focus(&model), Some(Id::Palette));
        let text = screen(&mut model);
        assert!(text.contains("┏ commands "), "{text}");
        assert!(text.contains("Switch theme"), "{text}");
        assert!(text.contains("Statistics"), "{text}");
        type_text(&mut model, "theme");
        assert_eq!(focus(&model), Some(Id::Palette));
        key(&mut model, KeyCode::Enter);

        // Running the entry closes the palette and opens the theme picker.
        assert!(!model.app.mounted(&Id::Palette));
        assert_eq!(focus(&model), Some(Id::Themes));
        let text = screen(&mut model);
        assert!(text.contains("┏ theme "), "{text}");
        assert!(text.contains("default  (current)"), "{text}");

        // Moving previews at once, without saving or moving the files cursor.
        key(&mut model, KeyCode::Down);
        assert_eq!(focus(&model), Some(Id::Themes));
        assert_eq!(model.theme_name, "default", "a preview is not a choice");
        let light = Theme::resolve(&model.palette_for("light")).unwrap();
        assert_eq!(model.theme.selection.fg, light.selection.fg);
        assert_ne!(model.theme.selection.fg, default_selection);
        assert_eq!(pointed(&mut model), files_cursor);

        // Esc put the previous theme back and closed the box.
        key(&mut model, KeyCode::Esc);
        assert_eq!(focus(&model), Some(Id::Files));
        assert!(!model.app.mounted(&Id::Themes));
        assert_eq!(model.theme.selection.fg, default_selection);
        assert_eq!(model.theme_name, "default");
        assert_eq!(pointed(&mut model), files_cursor);

        // Enter keeps the previewed theme and records it as the choice.
        ctrl_key(&mut model, 'p');
        type_text(&mut model, "theme");
        key(&mut model, KeyCode::Enter);
        assert_eq!(focus(&model), Some(Id::Themes));
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Enter);
        assert_eq!(focus(&model), Some(Id::Files));
        assert!(!model.app.mounted(&Id::Themes));
        assert_eq!(model.theme_name, "light");
        assert_eq!(model.theme.selection.fg, light.selection.fg);

        // The palette opens from the view's block mode too.
        key(&mut model, KeyCode::Right);
        ctrl_key(&mut model, 'p');
        type_text(&mut model, "theme");
        key(&mut model, KeyCode::Enter);
        assert_eq!(focus(&model), Some(Id::Themes));
        key(&mut model, KeyCode::Esc);
        assert_eq!(focus(&model), Some(Id::View));
    }

    #[test]
    fn command_palette_opens_the_statistics_popup_and_esc_closes_it() {
        let (_project, mut model) = on("para\n");

        // Ctrl+P, then typing filters the palette to the Statistics entry.
        ctrl_key(&mut model, 'p');
        assert_eq!(focus(&model), Some(Id::Palette));
        type_text(&mut model, "stat");
        assert_eq!(focus(&model), Some(Id::Palette));
        key(&mut model, KeyCode::Enter);

        // Running it closes the palette and opens the snapshot.
        assert!(!model.app.mounted(&Id::Palette));
        assert_eq!(focus(&model), Some(Id::Stats));
        let text = screen(&mut model);
        assert!(text.contains("┏ Statistics "), "{text}");
        for section in ["Specs", "Tracks", "Tasks", "Activity"] {
            assert!(text.contains(section), "`{section}` missing: {text}");
        }
        // The empty snapshot the tests start with is a stale cache.
        assert!(text.contains("(cached)"), "{text}");

        // Esc closes it and hands the focus back to the files pane.
        key(&mut model, KeyCode::Esc);
        assert!(!model.app.mounted(&Id::Stats));
        assert_eq!(focus(&model), Some(Id::Files));

        // q closes it too.
        ctrl_key(&mut model, 'p');
        type_text(&mut model, "stat");
        key(&mut model, KeyCode::Enter);
        assert_eq!(focus(&model), Some(Id::Stats));
        key(&mut model, KeyCode::Char('q'));
        assert!(!model.app.mounted(&Id::Stats));
        assert_eq!(focus(&model), Some(Id::Files));
    }

    #[test]
    fn command_palette_does_not_open_from_the_composer() {
        let (_project, mut model) = on("para\n");
        key(&mut model, KeyCode::Char('c'));
        assert_eq!(focus(&model), Some(Id::Composer));
        type_text(&mut model, "keep me");
        let text = typed(&mut model);
        assert_eq!(text, "keep me");

        // Ctrl-P is a letter to the composer's editor: no palette opens and
        // the text stays exactly as it was.
        ctrl_key(&mut model, 'p');
        assert_eq!(focus(&model), Some(Id::Composer));
        assert!(!model.app.mounted(&Id::Palette));
        assert_eq!(typed(&mut model), text);
    }

    #[test]
    fn t_jumps_to_the_tasks_group_from_both_panes() {
        let (_project, mut model) = with_task();
        assert_eq!(focus(&model), Some(Id::Files));

        key(&mut model, KeyCode::Char('t'));
        assert_eq!(focus(&model), Some(Id::Files));
        let row = pointed(&mut model);
        assert!(row.contains("show-stored-tasks"), "{row}");
        assert!(model.notice.is_empty(), "{}", model.notice);

        // From the view's block mode.
        key(&mut model, KeyCode::Right);
        assert_eq!(focus(&model), Some(Id::View));
        key(&mut model, KeyCode::Char('t'));
        assert_eq!(focus(&model), Some(Id::Files));

        // And from item mode.
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Char('>'));
        assert!(bar(&mut model).contains("↑↓ item"), "{}", bar(&mut model));
        key(&mut model, KeyCode::Char('t'));
        assert_eq!(focus(&model), Some(Id::Files));
    }

    #[test]
    fn a_popup_keeps_the_look_of_the_pane_under_it() {
        let (_project, mut model) = on("- one\n- two\n\ntail\n");
        let buffer = draw(&mut model);
        assert!(
            cursors(&model, &buffer).is_empty(),
            "nothing framed while the files have the focus"
        );
        assert!(rows(&buffer)[0].starts_with("┏ files "));
        // Under the composer: the view keeps its cursor frame, the files
        // pane stays unfocused.
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Char('c'));
        let buffer = draw(&mut model);
        assert_eq!(cursors(&model, &buffer).len(), 1);
        assert!(rows(&buffer)[0].starts_with("┌ files "));
        assert_eq!(framed(&mut model), "- one\n- two");
        // Under the quit box, from the files pane: the other way round.
        key(&mut model, KeyCode::Esc);
        key(&mut model, KeyCode::Left);
        key(&mut model, KeyCode::Char('q'));
        let buffer = draw(&mut model);
        assert!(cursors(&model, &buffer).is_empty());
        assert!(rows(&buffer)[0].starts_with("┏ files "));
        assert_eq!(
            bar(&mut model),
            "work · Tab: mail · quit? y / n  — y quit · n or Esc stays"
        );
        key(&mut model, KeyCode::Char('n'));
        assert_eq!(bar(&mut model), notice_bar("staying", FILES_HINT));
        // A notice goes in front of the pane's hint.
        model.update(Msg::Notice("something".to_string()));
        assert_eq!(bar(&mut model), notice_bar("something", FILES_HINT));
    }

    #[test]
    fn a_fresh_model_ticks_without_change() {
        // The first poll must not take the file it just opened as changed:
        // no reload, no notice, no second frame at startup.
        let (_project, mut model) = start(&[("specs/ctx.md", "a\n\nb\n")]);
        assert!(model.doc.is_some());
        assert!(!model.tick());
        assert!(model.notice.is_empty());
    }

    #[test]
    fn a_changed_file_reloads_in_place_and_a_vanished_one_closes() {
        let (project, mut model) = on("a\n\nb\n\nccc\nddd\n");
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Down);
        assert_eq!(framed(&mut model), "ccc ddd");
        // Unchanged: nothing happens, not even a notice, and no new frame.
        model.update(Msg::Notice("keep me".to_string()));
        assert!(!model.tick());
        assert_eq!(model.notice, "keep me");
        assert_eq!(framed(&mut model), "ccc ddd");
        // Changed on disk: reloaded, and the cursor keeps its block.
        project.write("specs/ctx.md", "a\n\nb\n\nccc\nddd\n\n^^^ note\n");
        assert!(model.tick());
        assert_eq!(model.notice, "file changed on disk — reloaded");
        assert_eq!(framed(&mut model), "ccc ddd");
        assert!(screen(&mut model).contains("^^^ note"));
        assert!(!model.tick());
        // Gone: closed, and the view says so.
        std::fs::remove_file(project.path("specs/ctx.md")).unwrap();
        assert!(model.tick());
        assert_eq!(model.notice, "file disappeared — closed");
        assert!(model.doc.is_none());
        assert_eq!(model.view().unwrap().target(), None);
        assert!(screen(&mut model).contains("select a file in the files pane"));
        assert_eq!(focus(&model), Some(Id::View));
        assert_eq!(
            bar(&mut model),
            notice_bar("file disappeared — closed", BLOCK_HINT)
        );
    }

    #[test]
    fn a_reload_keeps_or_cancels_the_open_comment() {
        let (project, mut model) = on("para one\n\npara two\n\ntail\n");
        key(&mut model, KeyCode::Char('c'));
        // Changed below the target: the comment stays open, and no reload
        // notice covers the bar.
        project.write(
            "specs/ctx.md",
            "para one\n\npara two\n\ntail\n\n^^^ from an agent\n",
        );
        model.tick();
        assert!(model.app.mounted(&Id::Composer));
        assert_eq!(focus(&model), Some(Id::Composer));
        assert_eq!(
            bar(&mut model),
            "work · Tab: mail · Enter add · Esc keeps the draft"
        );
        // The target's own lines are gone (it merged with the block below):
        // cancelled rather than misplaced. The old app then reports the
        // reload over its own cancellation notice, and so does this one.
        project.write("specs/ctx.md", "para one\npara two\n\ntail\n");
        model.tick();
        assert!(!model.app.mounted(&Id::Composer));
        assert!(model.target.is_none());
        assert_eq!(focus(&model), Some(Id::View));
        assert_eq!(model.notice, "file changed on disk — reloaded");
        assert_eq!(project.read("specs/ctx.md"), "para one\npara two\n\ntail\n");

        // An edit holds while its line still reads the same.
        let (project, mut model) = on("para\n\n^^^ old note\n\nnext\n");
        key(&mut model, KeyCode::Char('e'));
        project.write("specs/ctx.md", "para\n\n^^^ old note\n\nnext\n\nmore\n");
        model.tick();
        assert!(model.app.mounted(&Id::Composer));
        // Someone else reworded the remark: cancelled the same way.
        project.write("specs/ctx.md", "para\n\n^^^ someone else\n\nnext\n\nmore\n");
        model.tick();
        assert!(!model.app.mounted(&Id::Composer));
        assert!(model.target.is_none());
        assert_eq!(model.notice, "file changed on disk — reloaded");
        assert_eq!(
            project.read("specs/ctx.md"),
            "para\n\n^^^ someone else\n\nnext\n\nmore\n"
        );
    }

    #[test]
    fn a_follow_up_from_an_answer_is_aimed_at_the_block_above() {
        let (project, mut model) =
            on("para\n\n^^^ asked\n\n&&& answered\n\nnext\n");
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Enter);
        assert_eq!(focus(&model), Some(Id::Composer));
        let target = model.target.as_ref().unwrap();
        assert_eq!(
            (target.block, target.item, target.span.clone()),
            (0, None, 1..=1)
        );
        // The paragraph changes on disk meanwhile: the follow-up is
        // cancelled, since it must not land under a dialogue about other
        // text (the reload notice covers the cancellation, as ever).
        let changed = "para one\npara two\n\n^^^ asked\n\n&&& answered\n\nnext\n";
        project.write("specs/ctx.md", changed);
        assert!(model.tick());
        assert!(model.target.is_none());
        assert!(!model.app.mounted(&Id::Composer));
        assert_eq!(focus(&model), Some(Id::View));
        assert_eq!(model.notice, "file changed on disk — reloaded");
        assert_eq!(project.read("specs/ctx.md"), changed);
    }

    #[test]
    fn the_browser_follows_the_disk_and_view_d_only_deletes_remarks() {
        let (project, mut model) = start(&[("specs/ctx.md", "para\n")]);
        // In the view, `d` targets a remark, not a browser group.
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Char('d'));
        assert_eq!(
            bar(&mut model),
            notice_bar("no ^^^ remark here to delete", BLOCK_HINT)
        );
        // A file an agent adds is listed on the next look, and the cursor
        // keeps its file.
        project.write("specs/aaa.md", "x\n");
        model.refresh_browser();
        assert_eq!(pointed(&mut model), "ctx");
        assert_eq!(
            model.doc.as_ref().map(|d| d.path.clone()),
            Some(project.path("specs/ctx.md"))
        );
        let text = screen(&mut model);
        assert!(text.contains("aaa") && text.contains("ctx"), "{text}");
    }

    #[test]
    fn paging_reads_the_layout_of_the_last_frame() {
        let project = Project::new(&[]);
        for n in 0..30 {
            project.write(&format!("specs/s{n:02}.md"), "x\n");
        }
        // Before any frame, a page key is a single step.
        let mut model = model_on(&project);
        model.handle(&press(KeyCode::PageDown));
        assert_eq!(
            model.files().unwrap().state(),
            State::Single(StateValue::Usize(2))
        );
        // Against a frame: one page of the pane's rows, landing on a file.
        let mut model = model_on(&project);
        let name = |n: usize| format!("s{n:02}");
        assert_eq!(pointed(&mut model), name(0));
        key(&mut model, KeyCode::PageDown);
        assert_eq!(pointed(&mut model), name(ROWS));
        key(&mut model, KeyCode::PageDown);
        assert_eq!(pointed(&mut model), name(29), "clamped to the last file");
        key(&mut model, KeyCode::PageUp);
        assert_eq!(pointed(&mut model), name(29 - ROWS));
        key(&mut model, KeyCode::PageUp);
        key(&mut model, KeyCode::PageUp);
        assert_eq!(
            pointed(&mut model),
            name(0),
            "the first file is as far as it goes"
        );

        // The view pages by blocks, from where the last frame put them: the
        // framed block is three rows tall where the others are one.
        let content = (0..40).map(|n| format!("p{n}\n\n")).collect::<String>();
        let (_project, mut model) = on(&content);
        key(&mut model, KeyCode::Right);
        assert_eq!(framed(&mut model), "p0");
        key(&mut model, KeyCode::PageDown);
        assert_eq!(framed(&mut model), "p12");
        key(&mut model, KeyCode::PageDown);
        assert_eq!(framed(&mut model), "p24");
        key(&mut model, KeyCode::PageDown);
        assert_eq!(framed(&mut model), "p36");
        key(&mut model, KeyCode::PageDown);
        assert_eq!(
            framed(&mut model),
            "p39",
            "the last block is as far as it goes"
        );
        key(&mut model, KeyCode::PageDown);
        assert_eq!(framed(&mut model), "p39");
        // Back up the same way: a page above p39 is p26.
        key(&mut model, KeyCode::PageUp);
        assert_eq!(framed(&mut model), "p26");
    }

    #[test]
    fn crossterm_events_reach_the_components() {
        let held = XtermKeyEvent::new_with_kind(
            KeyCode::Char('j'),
            XtermKeyModifiers::NONE,
            XtermKeyEventKind::Repeat,
        );
        assert_eq!(
            to_event(XtermEvent::Key(held)),
            press(KeyCode::Char('j')),
            "a held key repeats here, where tuirealm's own conversion drops it"
        );
        let released = XtermKeyEvent::new_with_kind(
            KeyCode::Char('j'),
            XtermKeyModifiers::NONE,
            XtermKeyEventKind::Release,
        );
        assert_eq!(to_event(XtermEvent::Key(released)), Event::None);
        assert_eq!(
            to_event(XtermEvent::Resize(80, 24)),
            Event::WindowResize(80, 24)
        );
        let (_project, mut model) = on("para\n\n- one\n");
        // As the event loop delivers it: a crossterm key, through `handle`.
        draw(&mut model);
        model.handle(&to_event(XtermEvent::Key(XtermKeyEvent::new(
            KeyCode::Tab,
            XtermKeyModifiers::NONE,
        ))));
        assert_eq!(focus(&model), Some(Id::Mail));
        assert!(bar(&mut model).contains("mail · Tab: work"));
    }
}

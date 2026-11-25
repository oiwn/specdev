//! The tui-realm application: component ids, messages, and the model that
//! owns the project data and applies every message (task 0048).
//!
//! Components own their view state and keys and turn events into `Msg`s;
//! `Model::update` is the only place that touches the disk (under the
//! project lock) or moves focus. Domain data (`Doc`, `Browser`) stays plain
//! Rust and is pushed to components through their typed setters, reached
//! with `Model::component_mut`.
//!
//! The two panes are always mounted and hold the focus between them. A popup
//! (composer, confirm, help) is mounted when it opens and unmounted when it
//! closes, which hands the focus back to the pane it covered; the pane keeps
//! its focused look meanwhile (`AlwaysActive`, set by `draw`). The model
//! never reads a popup's state: a popup reports by message (`Submit`,
//! `Cancel`, `Discard`, `Confirmed`, `CloseHelp`, `QuitNow`) and the model
//! closes it. What a popup shows is pushed through attributes before it gets
//! the focus, built by the popup itself (`ComposerPane::attributes`,
//! `ConfirmPopup::attributes`):
//!
//! - `Composer`: `Title` is the box title (" comment ", " comment on item "
//!   or " edit remark "), `Text` the quoted target, `Value` the text the
//!   editor opens with (a kept draft, the remark being edited, or empty).
//! - `Confirm`: `Title` (" quit " or " delete remark ") and `Text` (the
//!   question).
//! - `Help`: nothing.
//!
//! Keys are read on the main thread (`Model::event_loop`), so nothing runs on
//! a second thread and the behavior tests start the same model; they reach
//! the focused component through `Model::handle`, like the event loop.
//! Ctrl-C and Ctrl-D are keys like any other: whichever component has the
//! focus turns them into `QuitNow` (`quit_now`).

use std::io::{BufWriter, Stdout};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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

use super::browser::{Browser, Group};
use super::composer::ComposerPane;
use super::confirm::ConfirmPopup;
use super::doc::{Doc, FileKind, remark_text};
use super::files::FilesPane;
use super::help::HelpPopup;
use super::theme::Theme;
use super::view::DocView;
use super::{POLL, Pending, short, stamp};
use crate::Error;
use crate::config::Config;
use crate::issue::cache::TaskClient;
use crate::lock::{ProjectLock, write_atomic};
use crate::md::DocKind;
use crate::service::Client;

/// Stored tasks refresh on the reload tick, never in a tight loop.
const ISSUE_REFRESH: Duration = Duration::from_secs(10);
/// The refresh runs on the UI thread, so a silent server gets a short deadline.
const ISSUE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Id {
    Files,
    View,
    Composer,
    Help,
    Confirm,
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
    /// `d` in the files pane: show or hide done tasks.
    ToggleDone,
    /// Open the composer on a target: block, and item in item mode. A
    /// `^^^`/`&&&` marker block composes for the block it belongs to.
    Compose {
        block: usize,
        item: Option<usize>,
    },
    /// Reopen the target's last `^^^` for editing.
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
    ShowHelp,
    CloseHelp,
    /// `q`/Esc at the top: quit (confirm if configured).
    Quit,
    /// Show this text in the notice bar.
    Notice(String),
    /// Tab: the other pane, open document or not.
    SwitchPane,
    /// `r`/`t`/`s` from either pane: the files pane takes the focus and its
    /// cursor goes to the first file of the group.
    JumpTo(Group),
    /// `[`/`]` from either pane: as `JumpTo`, for the previous/next group.
    JumpGroup(i32),
    /// `c` from either pane: the view takes the focus, and the composer
    /// opens on the block (or item) under its cursor.
    ComposeCursor,
    /// `e` from either pane: as `ComposeCursor`, editing the remark.
    EditCursor,
    /// Esc in the files pane: it leaves the view's list first when the item
    /// cursor outlived a pane switch, else it quits like `Quit`.
    EscFiles,
    /// Enter on an empty comment: the composer closes, nothing is written
    /// and nothing is kept.
    Discard,
    /// Ctrl-C or Ctrl-D: quit at once, whatever is open.
    QuitNow,
}

/// What the open composer is aimed at. The model keeps it, so the write is
/// decided here; the component only holds the text being typed.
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
}

pub struct Model {
    pub app: Application<Id, Msg, NoUserEvent>,
    pub root: PathBuf,
    pub theme: Theme,
    pub browser: Browser,
    pub doc: Option<Doc>,
    pub notice: String,
    pub confirm_delete: bool,
    pub confirm_quit: bool,
    pub quit: bool,
    /// The pane that has the focus, or had it before a popup opened.
    pane: Id,
    /// What the open composer is aimed at; `None` while none is open.
    target: Option<Target>,
    /// Comment text kept across composer closes, keyed by the target span.
    draft: Option<(RangeInclusive<usize>, String)>,
    /// The question the confirm popup is asking: one slot, so a delete and a
    /// quit prompt can never be open at once.
    pending: Option<Pending>,
    /// Last stored-task refresh; `None` means startup still owes one.
    last_issue_refresh: Option<Instant>,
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
        if !root.join("specs").is_dir() {
            return Err(Error::Usage(
                "No specs/ directory found. Run `specdev init` first.".to_string(),
            ));
        }
        let config = Config::load(root)?;
        let theme = Theme::resolve(&config.tui.palette)?;
        let mut model = Self {
            app: Self::application(&theme),
            root: root.to_path_buf(),
            theme,
            browser,
            doc: None,
            notice: String::new(),
            confirm_delete: config.tui.confirm_delete,
            confirm_quit: config.tui.confirm_quit,
            quit: false,
            pane: Id::Files,
            target: None,
            draft: None,
            pending: None,
            last_issue_refresh: None,
        };
        // The first file is visible without a keypress, like every later move.
        model.sync_files();
        Ok(model)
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
        app.active(&Id::Files).expect("the files pane is mounted");
        app
    }

    /// Feed one event to the focused component and apply the messages it
    /// returns. The event loop and the behavior tests both go through here.
    pub fn handle(&mut self, event: &Event<NoUserEvent>) {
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
                if !self.view_mut().is_some_and(DocView::leave_items) {
                    self.start_quit();
                }
            }
            Msg::ShowHelp => {
                self.open_popup(Id::Help, Box::new(HelpPopup::default()), []);
            }
            Msg::CloseHelp => self.close_popup(Id::Help),
            // The view has something to show only once a file is previewed.
            Msg::FocusView => {
                if self.doc.is_some() {
                    self.focus_pane(Id::View);
                }
            }
            Msg::FocusFiles => self.focus_pane(Id::Files),
            Msg::SwitchPane => self.focus_pane(match self.pane {
                Id::View => Id::Files,
                _ => Id::View,
            }),
            Msg::ToggleDone => {
                if let Some(files) = self.files_mut() {
                    files.toggle_done();
                }
                self.sync_files();
            }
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
        let files_width = self.files().map_or(18, |files| files.width(main.width));
        let [files_area, view_area] = Layout::horizontal([
            Constraint::Length(files_width),
            Constraint::Min(20),
        ])
        .areas(main);
        // A popup covers a pane without taking its look: the pane it opened
        // over keeps the frame and the cursor of the focused pane.
        let covered = self
            .app
            .focus()
            .is_some_and(|id| matches!(id, Id::Composer | Id::Confirm | Id::Help));
        for pane in [Id::Files, Id::View] {
            let _ = self.app.attr(
                &pane,
                Attribute::AlwaysActive,
                AttrValue::Flag(covered && pane == self.pane),
            );
        }
        let item_mode =
            self.pane == Id::View && self.view().is_some_and(DocView::in_item_mode);
        self.app.view(&Id::Files, frame, files_area);
        self.app.view(&Id::View, frame, view_area);
        self.draw_notice(frame, notice_area, item_mode);
        for id in [Id::Composer, Id::Confirm, Id::Help] {
            if self.app.mounted(&id) {
                self.app.view(&id, frame, area);
            }
        }
    }

    /// The last row: the hint of the pane in use, or of the open box, with
    /// the notice in front of it when there is one.
    fn draw_notice(&self, frame: &mut Frame, area: Rect, item_mode: bool) {
        let theme = &self.theme;
        let hint = match (&self.target, &self.pending) {
            (Some(target), _) if target.edit.is_some() => {
                "Enter save · Esc keeps the draft"
            }
            (Some(_), _) => "Enter add · Esc keeps the draft",
            (None, Some(pending)) => ConfirmPopup::bar(pending).1,
            (None, None) if item_mode => {
                "↑↓ item · c comment item · e edit · d delete remark · ← or Esc leave list · q quit"
            }
            (None, None) if self.pane == Id::View => {
                "↑↓ block · PgUp/PgDn page · → list items · ← files · c comment · e edit · d delete remark · q quit"
            }
            (None, None) => {
                "↑↓ file · PgUp/PgDn page · → view · [ ] group · r/t/s · d done · q quit · ? help"
            }
        };
        let line = if self.notice.is_empty() {
            Line::styled(hint, theme.muted)
        } else {
            Line::from(vec![
                Span::styled(&*self.notice, theme.heading),
                Span::styled(format!("  — {hint}"), theme.muted),
            ])
        };
        frame.render_widget(Paragraph::new(line), area);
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

    fn files_mut(&mut self) -> Option<&mut FilesPane> {
        self.component_mut(Id::Files)
    }

    fn view_mut(&mut self) -> Option<&mut DocView> {
        self.component_mut(Id::View)
    }

    /// Give the focus to a pane. Panes are always mounted, so this cannot miss.
    fn focus_pane(&mut self, id: Id) {
        self.pane = id;
        let _ = self.app.active(&id);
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

    /// Open a file without moving focus: the view starts at its top.
    fn preview(&mut self, path: &Path) {
        let label = path
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let issue = self.browser.issue(path).map(Doc::from_issue);
        let opened = match issue {
            Some(doc) => Ok(doc),
            None => Doc::open(path),
        };
        match opened {
            Ok(doc) => {
                self.notice.clear();
                self.doc = Some(doc);
                self.push_doc(true);
            }
            Err(e) => self.notice = format!("cannot open {label}: {e}"),
        }
    }

    /// `c`/`e` from either pane: the message acts on the view's target.
    fn at_cursor(&self, edit: bool) -> Option<Msg> {
        self.view()?.target().map(|(block, item)| {
            if edit {
                Msg::Edit { block, item }
            } else {
                Msg::Compose { block, item }
            }
        })
    }

    /// `c`: a new remark on the target. One open remark per target:
    /// commenting again rewords it. A `^^^`/`&&&` marker block is part of
    /// the block it belongs to: Enter or `c` on an answer follows up on
    /// that block's dialogue, and the remark lands after its last marker.
    fn start_compose(&mut self, block: usize, item: Option<usize>) -> Option<Msg> {
        let doc = self.doc.as_ref()?;
        // A marker block composes for the content block it belongs to, as a
        // whole; any other block is its own target.
        let (block, item) = match doc.attached_to(block) {
            Some(owner) if owner != block => (owner, None),
            _ => (block, item),
        };
        let vb = doc.blocks.get(block)?;
        if doc.open_remark(block, item).is_some() {
            return Some(Msg::Edit { block, item });
        }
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
        };
        self.open_composer(target, quote, text);
        None
    }

    /// `e`: reopen the target's last `^^^` (a remark block, the one under a
    /// block, or the picked item's) with its text in the editor.
    fn start_edit(&mut self, block: usize, item: Option<usize>) {
        let Some(doc) = &self.doc else {
            return;
        };
        let Some(line) = doc.remark_line(block, item) else {
            self.notice = self.no_remark_notice(block, item, "edit");
            return;
        };
        self.notice.clear();
        let original = doc.lines[line - 1].clone();
        let span = line..=line;
        let text = match self.draft.take() {
            Some((draft_span, text)) if draft_span == span => text,
            _ => remark_text(&original).to_string(),
        };
        // Quote what the remark is about: the item, else the selected block
        // or, on a marker, the block above it that isn't one.
        let quote = match item {
            Some(_) => doc.target_quote(block, item),
            None => doc
                .attached_to(block)
                .map(|b| doc.quote(b))
                .unwrap_or_default(),
        };
        self.open_composer(
            Target {
                block,
                item,
                span,
                edit: Some((line, original)),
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
        let title = match (&target.edit, target.item) {
            (Some(_), _) => ComposerPane::EDIT_REMARK,
            (None, Some(_)) => ComposerPane::COMMENT_ON_ITEM,
            (None, None) => ComposerPane::COMMENT,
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

    /// `d` in the view: delete the target's last `^^^`, after a y/n prompt
    /// unless `[tui] confirm_delete = false`.
    fn start_delete(&mut self, block: usize, item: Option<usize>) {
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

    /// Why `e`/`d` found nothing: on a list whose items carry the remarks,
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
        if doc.kind == FileKind::Issue {
            return Err(Error::Usage("stored tasks are read-only".to_string()));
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
            (true, Some(Pending::Quit)) => self.quit = true,
            (false, Some(Pending::Delete(..))) => self.notice = "kept".to_string(),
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
        let mut changed = self.reload_doc(false);
        if self.browser.stale() {
            self.refresh_browser();
            changed = true;
        }
        // Startup refreshes explicitly; ticks wait for the first interval.
        if self
            .last_issue_refresh
            .is_some_and(|_| self.issue_refresh_due())
        {
            changed |= match client {
                Some(client) => self.refresh_issues_with(client),
                None => self.refresh_issues(),
            };
        }
        changed
    }

    /// Read the Markdown list again without discarding the stored-task cache.
    pub fn refresh_browser(&mut self) {
        self.browser.reload_files(&self.root);
        self.sync_files();
    }

    /// One startup/tick refresh with the ordinary short-timeout socket client.
    fn refresh_issues(&mut self) -> bool {
        if !self.issue_refresh_due() {
            return false;
        }
        self.last_issue_refresh = Some(Instant::now());
        match Client::from_env() {
            Ok(client) => {
                self.refresh_issues_with(&client.with_timeout(ISSUE_TIMEOUT))
            }
            Err(_) => {
                self.browser.mark_issues_stale();
                self.sync_files();
                true
            }
        }
    }

    /// Refresh with a supplied client; errors only change the stale marker.
    pub(crate) fn refresh_issues_with(
        &mut self,
        client: &(impl TaskClient + ?Sized),
    ) -> bool {
        self.last_issue_refresh = Some(Instant::now());
        self.browser.refresh_issues(client);
        self.refresh_open_issue();
        self.sync_files();
        true
    }

    fn issue_refresh_due(&self) -> bool {
        self.last_issue_refresh
            .as_ref()
            .is_none_or(|at| at.elapsed() >= ISSUE_REFRESH)
    }

    /// Keep an open issue in step with a refresh without moving its cursor.
    fn refresh_open_issue(&mut self) {
        let updated = self
            .doc
            .as_ref()
            .filter(|doc| doc.kind == FileKind::Issue)
            .and_then(|doc| self.browser.issue(&doc.path))
            .map(Doc::from_issue);
        if let Some(doc) = updated {
            self.doc = Some(doc);
            self.push_doc(false);
        }
    }

    /// Reload the open file when its stamp changed, or on `force` after the
    /// model wrote it. True when the file was reloaded or closed.
    fn reload_doc(&mut self, force: bool) -> bool {
        let Some(doc) = &self.doc else {
            return false;
        };
        if doc.kind == FileKind::Issue {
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
        self.refresh_issues();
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
    const FILES_HINT: &str = "↑↓ file · PgUp/PgDn page · → view · [ ] group · r/t/s · d done · q quit · ? help";
    const BLOCK_HINT: &str = "↑↓ block · PgUp/PgDn page · → list items · ← files · c comment · e edit · d delete remark · q quit";
    const ITEM_HINT: &str = "↑↓ item · c comment item · e edit · d delete remark · ← or Esc leave list · q quit";

    /// A draft task file in the layout `specdev` writes it.
    const TASK: &str = "---\nid: 0001-x\nstatus: draft\nscope: []\ncreated: 2026-11-20\n---\n# Task: x\n\n## Plan\n\n- [ ] one\n\nSome paragraph.\n\n## Log\n\n- 2026-11-20 created: x\n";

    /// An archived task.
    const ARCHIVED: &str = "---\nid: 0000-old\nstatus: done\nscope: []\ncreated: 2026-11-19\n---\n# Task: old\n\n## Log\n\n- 2026-11-19 created: old\n";

    /// Wide enough for every hint behind a notice, tall enough for a page.
    const WIDTH: u16 = 200;
    /// Tall enough for a page, and for the help box (24 rows) to leave the
    /// notice bar visible.
    const HEIGHT: u16 = 30;
    /// Rows visible in each pane: the screen minus the notice bar and the
    /// pane's own borders. PageUp/PageDown move by this many.
    const ROWS: usize = HEIGHT as usize - 3;

    /// A scratch project: `specs/` with its subdirectories, holding these files.
    struct Project {
        dir: tempfile::TempDir,
    }

    impl Project {
        fn new(files: &[(&str, &str)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            for sub in ["specs/tasks/done", "specs/tracks"] {
                std::fs::create_dir_all(dir.path().join(sub)).unwrap();
            }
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
        for popup in [Id::Composer, Id::Help, Id::Confirm] {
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
    fn arrows_and_tab_walk_between_the_panes() {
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
        key(&mut model, KeyCode::Tab);
        assert_eq!(focus(&model), Some(Id::View));
        key(&mut model, KeyCode::Tab);
        assert_eq!(focus(&model), Some(Id::Files));

        // A file that cannot be read opens nothing: → has nowhere to go,
        // while Tab still switches, onto an empty view.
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
        key(&mut model, KeyCode::Tab);
        assert_eq!(focus(&model), Some(Id::View));
        assert!(screen(&mut model).contains("select a file in the files pane"));
        // Esc on the empty view has nowhere left to go but the quit prompt.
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
            ("specs/tasks/0001-x.md", TASK),
            ("specs/ctx.md", "para\n"),
        ]);
        assert_eq!(pointed(&mut model), "alpha");
        key(&mut model, KeyCode::Char('t'));
        assert_eq!(pointed(&mut model), "0001-x (draft)");
        key(&mut model, KeyCode::Char('s'));
        assert_eq!(pointed(&mut model), "ctx");
        // From the view: the jump lands back in the files pane.
        key(&mut model, KeyCode::Tab);
        assert_eq!(bar(&mut model), BLOCK_HINT);
        key(&mut model, KeyCode::Char('r'));
        assert_eq!(pointed(&mut model), "alpha");
        assert_eq!(
            (focus(&model), bar(&mut model)),
            (Some(Id::Files), FILES_HINT.to_string())
        );
        // `[` and `]` go to the previous and the next group, and stop at the ends.
        key(&mut model, KeyCode::Char(']'));
        assert_eq!(pointed(&mut model), "0001-x (draft)");
        key(&mut model, KeyCode::Char(']'));
        assert_eq!(pointed(&mut model), "ctx");
        key(&mut model, KeyCode::Char(']'));
        assert_eq!(pointed(&mut model), "ctx", "the folded archive is no group");
        key(&mut model, KeyCode::Char('['));
        key(&mut model, KeyCode::Char('['));
        key(&mut model, KeyCode::Char('['));
        assert_eq!(pointed(&mut model), "alpha", "no group before the first");

        // No such group: a notice, and the cursor keeps its file.
        let (_project, mut model) = on("para\n");
        key(&mut model, KeyCode::Char('r'));
        assert_eq!(bar(&mut model), format!("no tracks files  — {FILES_HINT}"));
        assert_eq!(pointed(&mut model), "ctx");
    }

    #[test]
    fn esc_leaves_the_list_then_the_view_then_asks() {
        let (project, mut model) = on("- one\n- two\n\ntail\n");
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Char('>'));
        assert_eq!(bar(&mut model), ITEM_HINT);
        // The item cursor outlives a pane switch: Esc in the files pane
        // only leaves the list.
        key(&mut model, KeyCode::Tab);
        key(&mut model, KeyCode::Esc);
        assert!(!model.view().unwrap().in_item_mode());
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(focus(&model), Some(Id::Files));
        // In the view, Esc goes back to the files; only there does it ask.
        key(&mut model, KeyCode::Tab);
        assert_eq!(bar(&mut model), BLOCK_HINT);
        key(&mut model, KeyCode::Esc);
        assert_eq!(focus(&model), Some(Id::Files));
        assert!(!model.app.mounted(&Id::Confirm));
        key(&mut model, KeyCode::Esc);
        assert_eq!(focus(&model), Some(Id::Confirm));
        assert_eq!(bar(&mut model), "quit? y / n  — y quit · n or Esc stays");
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
        assert_eq!(bar(&mut model), "Enter add · Esc keeps the draft");
        type_text(&mut model, "check this");
        assert_eq!(typed(&mut model), "check this");
        // Esc closes the composer and writes nothing.
        key(&mut model, KeyCode::Esc);
        assert!(!model.app.mounted(&Id::Composer));
        assert_eq!(focus(&model), Some(Id::View));
        assert_eq!(project.read("specs/ctx.md"), "para one\n\npara two\n");
        assert_eq!(
            bar(&mut model),
            format!("comment kept as draft — c reopens it  — {BLOCK_HINT}")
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
        assert_eq!(
            bar(&mut model),
            format!("comment cancelled  — {BLOCK_HINT}")
        );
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
            format!("remark added: note  — {BLOCK_HINT}")
        );
        assert_eq!(framed(&mut model), "para one", "the cursor keeps its block");

        // A target that may not carry a remark says so, and opens nothing.
        let (_project, mut model) = start(&[("specs/tasks/0001-x.md", TASK)]);
        key(&mut model, KeyCode::Char('c'));
        assert_eq!(focus(&model), Some(Id::View));
        assert!(!model.app.mounted(&Id::Composer));
        assert_eq!(
            bar(&mut model),
            format!("frontmatter is specdev-owned  — {BLOCK_HINT}")
        );
    }

    #[test]
    fn e_rewords_a_remark_and_c_reopens_an_open_one() {
        let (project, mut model) =
            on("para\n\n^^^ old note\n\n- one\n  ^^^ item note\n");
        key(&mut model, KeyCode::Char('e'));
        assert_eq!(focus(&model), Some(Id::Composer));
        assert!(screen(&mut model).contains("┏ edit remark "));
        assert_eq!(typed(&mut model), "old note");
        assert_eq!(bar(&mut model), "Enter save · Esc keeps the draft");
        type_text(&mut model, " plus");
        key(&mut model, KeyCode::Enter);
        assert_eq!(
            project.read("specs/ctx.md"),
            "para\n\n^^^ old note plus\n\n- one\n  ^^^ item note\n"
        );
        assert_eq!(
            bar(&mut model),
            format!("remark updated: old note plus  — {BLOCK_HINT}")
        );
        assert_eq!(framed(&mut model), "para");
        // On the remark block itself, `c` edits it too, quoting the block above.
        key(&mut model, KeyCode::Down);
        assert_eq!(framed(&mut model), "^^^ old note plus");
        key(&mut model, KeyCode::Char('c'));
        assert!(screen(&mut model).contains("┏ edit remark "));
        assert!(screen(&mut model).contains("│ para"));
        key(&mut model, KeyCode::Esc);
        // In item mode, `e` edits the item's remark.
        key(&mut model, KeyCode::Down);
        key(&mut model, KeyCode::Char('>'));
        key(&mut model, KeyCode::Char('e'));
        assert!(screen(&mut model).contains("┏ edit remark "));
        assert!(screen(&mut model).contains("│ one"));
        assert_eq!(typed(&mut model), "item note");
        key(&mut model, KeyCode::Esc);
        // Off the items, the list has no remark of its own: the notice
        // points at item mode.
        key(&mut model, KeyCode::Char('<'));
        key(&mut model, KeyCode::Char('e'));
        assert!(!model.app.mounted(&Id::Composer));
        assert_eq!(
            bar(&mut model),
            format!("pick an item with → to edit its remark  — {BLOCK_HINT}")
        );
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
            "delete \"^^^ second\"?  — y delete · n or Esc keeps it"
        );
        // While the box is open only its keys count: the cursor under it
        // stays put, framed as it was.
        assert_eq!(framed(&mut model), "- one\n^^^ first\n^^^ second");
        key(&mut model, KeyCode::Char('j'));
        assert!(model.app.mounted(&Id::Confirm));
        key(&mut model, KeyCode::Char('n'));
        assert_eq!(bar(&mut model), format!("kept  — {ITEM_HINT}"));
        key(&mut model, KeyCode::Char('d'));
        key(&mut model, KeyCode::Esc);
        assert_eq!(bar(&mut model), format!("kept  — {ITEM_HINT}"));
        assert_eq!(project.read("specs/ctx.md"), original);
        // `y` deletes the last remark; again, the next one.
        key(&mut model, KeyCode::Char('d'));
        key(&mut model, KeyCode::Char('y'));
        assert_eq!(project.read("specs/ctx.md"), "- one\n  ^^^ first\n- two\n");
        assert_eq!(bar(&mut model), format!("remark deleted  — {ITEM_HINT}"));
        assert_eq!(framed(&mut model), "- one\n^^^ first");
        key(&mut model, KeyCode::Char('d'));
        key(&mut model, KeyCode::Char('y'));
        assert_eq!(project.read("specs/ctx.md"), "- one\n- two\n");
        key(&mut model, KeyCode::Char('d'));
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(
            bar(&mut model),
            format!("no ^^^ remark here to delete  — {ITEM_HINT}")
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
        assert_eq!(bar(&mut model), format!("remark deleted  — {BLOCK_HINT}"));

        // Refused before any prompt: an answered remark stays.
        let answered = "para\n\n^^^ asked\n&&& answered\n\nnext\n";
        let (project, mut model) = on(answered);
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Char('d'));
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(
            model.notice,
            "answered remarks stay; edit it, or let the agent compress the dialogue"
        );
        assert_eq!(project.read("specs/ctx.md"), answered);

        // A list whose items carry the remarks points at item mode.
        let (_project, mut model) = on("- one\n  ^^^ item note\n- two\n");
        key(&mut model, KeyCode::Right);
        key(&mut model, KeyCode::Char('d'));
        assert!(!model.app.mounted(&Id::Confirm));
        assert_eq!(
            bar(&mut model),
            format!("pick an item with → to delete its remark  — {BLOCK_HINT}")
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
        key(&mut model, KeyCode::Tab);
        key(&mut model, KeyCode::Char('q'));
        let buffer = draw(&mut model);
        assert!(cursors(&model, &buffer).is_empty());
        assert!(rows(&buffer)[0].starts_with("┏ files "));
        assert_eq!(bar(&mut model), "quit? y / n  — y quit · n or Esc stays");
        key(&mut model, KeyCode::Char('n'));
        assert_eq!(bar(&mut model), format!("staying  — {FILES_HINT}"));
        // A notice goes in front of the pane's hint.
        model.update(Msg::Notice("something".to_string()));
        assert_eq!(bar(&mut model), format!("something  — {FILES_HINT}"));
    }

    #[test]
    fn a_fresh_model_ticks_without_change() {
        // The first poll must not take the file it just opened as changed:
        // no reload, no notice, no second frame at startup.
        let (_project, mut model) = start(&[
            ("specs/ctx.md", "a\n\nb\n"),
            ("specs/tasks/0001-x.md", TASK),
        ]);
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
            format!("file disappeared — closed  — {BLOCK_HINT}")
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
        assert_eq!(bar(&mut model), "Enter add · Esc keeps the draft");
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
    fn d_folds_the_done_archive_and_the_list_follows_the_disk() {
        let (project, mut model) = start(&[
            ("specs/ctx.md", "para\n"),
            ("specs/tasks/done/0000-old.md", ARCHIVED),
        ]);
        let text = screen(&mut model);
        assert!(
            text.contains("── done (1) ▸ d") && !text.contains("0000-old"),
            "{text}"
        );
        key(&mut model, KeyCode::Char('d'));
        assert!(screen(&mut model).contains("── done (1) ▾"));
        assert_eq!(pointed(&mut model), "ctx", "the cursor keeps its file");
        // An archived task opens read-only.
        key(&mut model, KeyCode::Down);
        assert_eq!(pointed(&mut model), "0000-old (done)");
        assert!(screen(&mut model).contains(" — read-only "));
        // Folding again drops its row: the cursor falls back to the file above.
        key(&mut model, KeyCode::Char('d'));
        assert_eq!(pointed(&mut model), "ctx");
        // In the view, `d` does not fold.
        key(&mut model, KeyCode::Tab);
        key(&mut model, KeyCode::Char('d'));
        assert!(screen(&mut model).contains("── done (1) ▸ d"));
        assert_eq!(
            bar(&mut model),
            format!("no ^^^ remark here to delete  — {BLOCK_HINT}")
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
        assert_eq!(focus(&model), Some(Id::View));
    }
}

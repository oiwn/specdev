//! `specdev tui`: an interactive viewer for the specs directory. Browse
//! files, read them as blocks, and drop a one-line `^^^` remark on a block.
//!
//! The TUI is the operator's instrument: it writes `^^^` lines only (the
//! agent answers with `&&&` later). It holds no project lock while running —
//! agents keep working — and takes it only for the moment of a write. Files
//! are re-parsed when they change on disk, so agent edits appear live.

pub mod browser;
pub mod doc;
pub mod input;
pub mod render;
mod theme;

use std::path::{Path, PathBuf};
use std::time::Duration;

use ratatui::crossterm::event::{
    self, Event, KeyEvent, KeyEventKind, KeyModifiers,
};

use crate::Error;
use crate::config::Config;
use crate::lock::{ProjectLock, write_atomic};
use crate::md;

use browser::{Browser, FlatItem, Group};
use doc::Doc;
use input::Input;
use theme::Theme;

const POLL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Browser,
    Doc,
}

/// A pending confirmation, answered with `y`, `n`, or Esc: one slot, so a
/// delete prompt and a quit prompt can never be open at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    /// Delete the `^^^` remark on this line, with its original text.
    Delete(usize, String),
    Quit,
}

/// The comment being written: which block it targets, the quoted line, and
/// the one-line editor. Closed with Esc, the draft is kept and reopens with
/// the same text when the same block is commented again.
#[derive(Debug, Clone)]
pub struct Composer {
    pub block: usize,
    /// The list item commented, when the comment targets one.
    pub item: Option<usize>,
    pub span: std::ops::RangeInclusive<usize>,
    pub quote: String,
    pub input: Input,
    /// Editing an existing `^^^`: its source line and original text.
    pub edit: Option<(usize, String)>,
}

pub struct App {
    pub root: PathBuf,
    pub theme: Theme,
    pub browser: Browser,
    pub items: Vec<FlatItem>,
    pub browser_sel: usize,
    pub doc: Option<Doc>,
    pub doc_sel: usize,
    /// Item mode (`>` on a list): the cursor is on one item of the list.
    pub item_sel: Option<usize>,
    /// First visible row of the view. The render keeps the selection in
    /// view and only scrolls when it would leave, so it stays put otherwise.
    pub scroll: std::cell::Cell<u16>,
    /// Visible rows of the files pane and of the view, from the last draw;
    /// PageUp/PageDown move by these.
    pub page: std::cell::Cell<(u16, u16)>,
    /// Top row of each view block on the layout canvas, from the last draw.
    pub block_tops: std::cell::RefCell<Vec<u16>>,
    /// The `done/` archive is folded unless toggled open with `d`.
    pub show_done: bool,
    pub focus: Focus,
    pub composer: Option<Composer>,
    /// Comment text kept across modal closes, keyed by the target span.
    pub draft: Option<(std::ops::RangeInclusive<usize>, Input)>,
    pub notice: String,
    /// A pending confirmation: a delete or a quit.
    pub confirm: Option<Pending>,
    /// `[tui] confirm_delete`: ask before `d` deletes a remark.
    pub confirm_delete: bool,
    /// `[tui] confirm_quit`: ask before `q` or Esc quits.
    pub confirm_quit: bool,
    pub help: bool,
    pub quit: bool,
}

pub fn run(root: &Path) -> Result<(), Error> {
    if !root.join("specs").is_dir() {
        return Err(Error::Usage(
            "No specs/ directory found. Run `specdev init` first.".to_string(),
        ));
    }
    let config = Config::load(root)?;
    let theme = Theme::resolve(&config.tui.palette)?;
    let browser = Browser::load(root);
    let mut app = App {
        items: browser.flat(false),
        browser,
        browser_sel: 0,
        doc: None,
        doc_sel: 0,
        item_sel: None,
        scroll: Default::default(),
        page: Default::default(),
        block_tops: Default::default(),
        show_done: false,
        focus: Focus::Browser,
        composer: None,
        draft: None,
        notice: String::new(),
        confirm: None,
        confirm_delete: config.tui.confirm_delete,
        confirm_quit: config.tui.confirm_quit,
        help: false,
        quit: false,
        root: root.to_path_buf(),
        theme,
    };
    // The first file is visible without a keypress, like every later move.
    if let Some(i) = app.items.iter().position(|i| i.entry.is_some()) {
        app.browser_sel = i;
        app.preview();
    }
    let mut terminal = ratatui::init();
    let result = app.event_loop(&mut terminal);
    ratatui::restore();
    result
}

impl App {
    fn event_loop(
        &mut self,
        terminal: &mut ratatui::DefaultTerminal,
    ) -> Result<(), Error> {
        loop {
            terminal
                .draw(|f| render::draw(f, self))
                .map_err(Error::from)?;
            if event::poll(POLL).map_err(Error::from)?
                && let Event::Key(key) = event::read().map_err(Error::from)?
                && matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat)
            {
                self.on_key(key);
            }
            self.tick();
            if self.quit {
                return Ok(());
            }
        }
    }

    /// Keys, by mode: composing, help, then the normal browser/doc modes.
    fn on_key(&mut self, key: KeyEvent) {
        if self.composer.is_some() {
            self.on_compose_key(key);
            return;
        }
        if self.help {
            self.help = false;
            return;
        }
        // Ctrl-C and Ctrl-D cut through a pending prompt too.
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, event::KeyCode::Char('c' | 'd'))
        {
            self.quit = true;
            return;
        }
        if let Some(pending) = self.confirm.clone() {
            match key.code {
                event::KeyCode::Char('y') => {
                    self.confirm = None;
                    match pending {
                        Pending::Delete(line, original) => {
                            self.delete_remark(line, &original);
                        }
                        Pending::Quit => self.quit = true,
                    }
                }
                event::KeyCode::Char('n') | event::KeyCode::Esc => {
                    self.confirm = None;
                    self.notice = match pending {
                        Pending::Delete(..) => "kept".to_string(),
                        Pending::Quit => "staying".to_string(),
                    };
                }
                // While the box is open only its keys count: the panes
                // behind it stay put, and the question waits.
                _ => {}
            }
            return;
        }
        match key.code {
            event::KeyCode::Char('q') => self.start_quit(),
            event::KeyCode::Tab => {
                self.focus = match self.focus {
                    Focus::Browser => Focus::Doc,
                    Focus::Doc => Focus::Browser,
                };
            }
            event::KeyCode::Char('?') => self.help = true,
            event::KeyCode::Char('d') => match self.focus {
                Focus::Browser => {
                    self.show_done = !self.show_done;
                    self.refresh_items();
                }
                Focus::Doc => self.start_delete(),
            },
            event::KeyCode::Char('r') => self.jump_to(Group::Tracks),
            event::KeyCode::Char('t') => self.jump_to(Group::Tasks),
            event::KeyCode::Char('s') => self.jump_to(Group::Specs),
            event::KeyCode::Char('>') => self.enter_items(),
            event::KeyCode::Char('<') => self.item_sel = None,
            event::KeyCode::Esc => {
                if self.item_sel.is_some() {
                    self.item_sel = None;
                } else if self.focus == Focus::Doc && self.doc.is_some() {
                    self.focus = Focus::Browser;
                } else {
                    self.start_quit();
                }
            }
            event::KeyCode::Up | event::KeyCode::Char('k') => {
                self.move_selection(-1)
            }
            event::KeyCode::Down | event::KeyCode::Char('j') => {
                self.move_selection(1)
            }
            event::KeyCode::PageUp => self.page(-1),
            event::KeyCode::PageDown => self.page(1),
            // →/← walk right and left: files → view → list items, and back.
            event::KeyCode::Left | event::KeyCode::Char('h') => match self.focus {
                Focus::Browser => {}
                Focus::Doc if self.item_sel.is_some() => self.item_sel = None,
                Focus::Doc => self.focus = Focus::Browser,
            },
            event::KeyCode::Right | event::KeyCode::Char('l') => match self.focus {
                Focus::Browser => {
                    if self.doc.is_some() {
                        self.focus = Focus::Doc;
                    }
                }
                Focus::Doc => self.enter_items(),
            },
            event::KeyCode::Char('[') => {
                self.focus = Focus::Browser;
                self.jump_group(-1);
            }
            event::KeyCode::Char(']') => {
                self.focus = Focus::Browser;
                self.jump_group(1);
            }
            event::KeyCode::Enter | event::KeyCode::Char('g') => match self.focus {
                Focus::Browser => {
                    if self.doc.is_some() {
                        self.focus = Focus::Doc;
                    }
                }
                Focus::Doc => self.start_compose(),
            },
            event::KeyCode::Char('c') => {
                self.focus = Focus::Doc;
                self.start_compose();
            }
            event::KeyCode::Char('e') => {
                self.focus = Focus::Doc;
                self.start_edit();
            }
            _ => {}
        }
    }

    fn move_selection(&mut self, delta: i32) {
        match self.focus {
            Focus::Browser => {
                let len = self.items.len() as i32;
                let mut i = self.browser_sel as i32;
                if len == 0 {
                    return;
                }
                loop {
                    i += delta;
                    if !(0..len).contains(&i) {
                        return;
                    }
                    if self.items[i as usize].entry.is_some() {
                        self.browser_sel = i as usize;
                        // The file under the cursor is always the one shown.
                        self.preview();
                        return;
                    }
                }
            }
            Focus::Doc => {
                if let Some(doc) = &self.doc {
                    let len = doc.blocks.len() as i32;
                    if len == 0 {
                        return;
                    }
                    // Item mode walks the list; past either end it leaves
                    // the list onto the neighboring block.
                    if let Some(item) = self.item_sel {
                        let count = match &doc.blocks[self.doc_sel].md.kind {
                            md::DocKind::List { items } => items.len() as i32,
                            _ => 0,
                        };
                        let next = item as i32 + delta;
                        if (0..count).contains(&next) {
                            self.item_sel = Some(next as usize);
                            return;
                        }
                        self.item_sel = None;
                    }
                    self.doc_sel =
                        (self.doc_sel as i32 + delta).clamp(0, len - 1) as usize;
                }
            }
        }
    }

    /// PageUp/PageDown: one page of the focused pane, using the sizes of the
    /// last draw. Before any draw it is a single step.
    fn page(&mut self, delta: i32) {
        let (files_rows, view_rows) = self.page.get();
        match self.focus {
            Focus::Browser => {
                let len = self.items.len() as i32;
                if len == 0 || files_rows == 0 {
                    return self.move_selection(delta);
                }
                let target = (self.browser_sel as i32 + delta * files_rows as i32)
                    .clamp(0, len - 1) as usize;
                // Land on a file: onward past headers, else back toward the cursor.
                let file = |i: &usize| self.items[*i].entry.is_some();
                let found = if delta > 0 {
                    (target..self.items.len())
                        .find(file)
                        .or_else(|| (self.browser_sel..target).rev().find(file))
                } else {
                    (0..=target)
                        .rev()
                        .find(file)
                        .or_else(|| (target..self.browser_sel).find(file))
                };
                if let Some(i) = found
                    && i != self.browser_sel
                {
                    self.browser_sel = i;
                    self.preview();
                }
            }
            Focus::Doc => {
                let tops = self.block_tops.borrow().clone();
                let Some(&top) = tops.get(self.doc_sel) else {
                    return self.move_selection(delta);
                };
                let blocks = self.doc.as_ref().map_or(0, |d| d.blocks.len());
                if view_rows == 0 || tops.len() < 2 || tops.len() != blocks {
                    return self.move_selection(delta);
                }
                self.item_sel = None;
                let last = tops.len() - 1;
                // The block a page away, but always at least one block.
                self.doc_sel = if delta > 0 {
                    let far = top.saturating_add(view_rows);
                    let i = tops.iter().rposition(|&t| t <= far).unwrap_or(0);
                    i.max(self.doc_sel + 1).min(last)
                } else {
                    let near = top.saturating_sub(view_rows);
                    let i = tops.iter().position(|&t| t >= near).unwrap_or(0);
                    i.min(self.doc_sel.saturating_sub(1))
                };
            }
        }
    }

    /// `>` on a list block: put the cursor on its first item.
    fn enter_items(&mut self) {
        let Some(doc) = &self.doc else { return };
        if self.focus != Focus::Doc || self.item_sel.is_some() {
            return;
        }
        match doc.blocks.get(self.doc_sel).map(|b| &b.md.kind) {
            Some(md::DocKind::List { items }) if !items.is_empty() => {
                self.item_sel = Some(0);
            }
            _ => self.notice = "> picks items of a list block".to_string(),
        }
    }

    /// Rebuild the browser rows (after a reload or a `d` toggle), keeping
    /// the cursor on the same file, else on the nearest file before it.
    fn refresh_items(&mut self) {
        let current = self
            .items
            .get(self.browser_sel)
            .and_then(|i| i.entry.as_ref())
            .map(|e| (e.path.clone(), e.group));
        self.items = self.browser.flat(self.show_done);
        let same = current.as_ref().and_then(|(path, _)| {
            self.items
                .iter()
                .position(|i| i.entry.as_ref().is_some_and(|e| &e.path == path))
        });
        let fallback = || {
            let group = current.as_ref().map(|(_, g)| *g);
            let before = self.items.iter().rposition(|i| {
                i.entry.is_some() && group.is_some_and(|g| i.group <= g)
            });
            before.or_else(|| self.items.iter().position(|i| i.entry.is_some()))
        };
        match same.or_else(fallback) {
            Some(i) if same.is_some() => self.browser_sel = i,
            Some(i) => {
                self.browser_sel = i;
                self.preview();
            }
            None => self.browser_sel = 0,
        }
    }

    /// ←/→: first file of the previous/next group (root files, tasks,
    /// tracks, done).
    fn jump_group(&mut self, delta: i32) {
        if self.focus != Focus::Browser {
            return;
        }
        let Some(current) = self
            .items
            .get(self.browser_sel)
            .map(|i| i.group)
            .or_else(|| self.items.first().map(|i| i.group))
        else {
            return;
        };
        // Groups are contiguous in `flat()`: the first entry of each is its start.
        let mut starts: Vec<(Group, usize)> = Vec::new();
        for (i, item) in self.items.iter().enumerate() {
            if item.entry.is_some()
                && starts.last().is_none_or(|(g, _)| *g != item.group)
            {
                starts.push((item.group, i));
            }
        }
        let Some(pos) = starts.iter().position(|(g, _)| *g == current) else {
            return;
        };
        let next = pos as i32 + delta;
        if !(0..starts.len() as i32).contains(&next) {
            return;
        }
        self.browser_sel = starts[next as usize].1;
        self.preview();
    }

    /// `r`/`t`/`s`: cursor to the first file of tracks/tasks/specs, from
    /// either pane.
    fn jump_to(&mut self, group: Group) {
        match self
            .items
            .iter()
            .position(|i| i.group == group && i.entry.is_some())
        {
            Some(i) => {
                self.focus = Focus::Browser;
                self.browser_sel = i;
                self.preview();
            }
            None => self.notice = format!("no {} files", group.title()),
        }
    }

    /// Open the file under the browser cursor without moving focus.
    fn preview(&mut self) {
        let Some(entry) = self
            .items
            .get(self.browser_sel)
            .and_then(|i| i.entry.clone())
        else {
            return;
        };
        match Doc::open(&entry.path) {
            Ok(doc) => {
                self.notice = String::new();
                self.doc = Some(doc);
                self.doc_sel = 0;
                self.item_sel = None;
                self.scroll.set(0);
            }
            Err(e) => self.notice = format!("cannot open {}: {e}", entry.label),
        }
    }

    fn start_compose(&mut self) {
        let Some(doc) = &self.doc else { return };
        let Some(block) = doc.blocks.get(self.doc_sel) else {
            return;
        };
        // One open remark per target: commenting again rewords it. After an
        // `&&&` answer, a new remark is a follow-up.
        if doc.open_remark(self.doc_sel, self.item_sel).is_some() {
            self.start_edit();
            return;
        }
        if !block.commentable {
            self.notice = block.reason.to_string();
            return;
        }
        self.notice = String::new();
        let span = doc.target_span(self.doc_sel, self.item_sel);
        // Esc kept a draft: reopening the same target restores its text.
        let input = match self.draft.take() {
            Some((draft_span, input)) if draft_span == span => input,
            _ => Input::default(),
        };
        self.composer = Some(Composer {
            block: self.doc_sel,
            item: self.item_sel,
            span,
            quote: doc.target_quote(self.doc_sel, self.item_sel),
            input,
            edit: None,
        });
    }

    /// `e`: reopen the target's last `^^^` (a remark block, the one under a
    /// block, or the picked item's) with its text in the editor.
    fn start_edit(&mut self) {
        let Some(doc) = &self.doc else { return };
        let Some(line) = doc.remark_line(self.doc_sel, self.item_sel) else {
            self.notice = self.no_remark_notice("edit");
            return;
        };
        self.notice = String::new();
        let original = doc.lines[line - 1].clone();
        let span = line..=line;
        let input = match self.draft.take() {
            Some((draft_span, input)) if draft_span == span => input,
            _ => Input::with_text(doc::remark_text(&original)),
        };
        // Quote what the remark is about: the item, else the selected block
        // or, on a marker, the nearest block above that isn't one.
        let quote = match self.item_sel {
            Some(_) => doc.target_quote(self.doc_sel, self.item_sel),
            None => (0..=self.doc_sel)
                .rev()
                .find(|&b| {
                    !matches!(
                        doc.blocks[b].md.kind,
                        md::DocKind::Paragraph { marker: Some(_) }
                    )
                })
                .map(|b| doc.quote(b))
                .unwrap_or_default(),
        };
        self.composer = Some(Composer {
            block: self.doc_sel,
            item: self.item_sel,
            span,
            quote,
            input,
            edit: Some((line, original)),
        });
    }

    fn on_compose_key(&mut self, key: KeyEvent) {
        let Some(composer) = &mut self.composer else {
            return;
        };
        match key.code {
            event::KeyCode::Esc => {
                // The draft survives: same block, same text next time.
                let draft = (composer.span.clone(), composer.input.clone());
                self.draft = Some(draft);
                self.composer = None;
                self.notice = "comment kept as draft — c reopens it".to_string();
            }
            event::KeyCode::Enter => {
                let text = composer.input.text();
                if text.trim().is_empty() {
                    self.composer = None;
                    self.notice = "comment cancelled".to_string();
                } else {
                    self.submit(text);
                }
            }
            _ => composer.input.handle(key),
        }
    }

    /// Insert, take the project lock only for the write, reload in place.
    fn submit(&mut self, text: String) {
        let target = self
            .composer
            .as_ref()
            .map(|c| (c.block, c.item, c.edit.clone()));
        let (Some(doc), Some((block, item, edit))) = (&self.doc, target) else {
            return;
        };
        let result = match &edit {
            Some((line, original)) => doc.replace_remark(*line, original, &text),
            None => doc.insert_remark(block, item, &text),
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
                self.composer = None;
                self.draft = None;
                let done = if edit.is_some() { "updated" } else { "added" };
                self.notice = format!("remark {done}: {}", short(&text));
                self.reload_doc(true);
            }
            Err(e) => self.notice = format!("write failed: {e}"),
        }
    }

    /// `q`, or Esc with nowhere left to go: quit after a y/n prompt unless
    /// `[tui] confirm_quit = false`.
    fn start_quit(&mut self) {
        if self.confirm_quit {
            self.notice = "quit? y / n".to_string();
            self.confirm = Some(Pending::Quit);
        } else {
            self.quit = true;
        }
    }

    /// `d` in the view: delete the target's last `^^^`, after a y/n prompt
    /// unless `[tui] confirm_delete = false`.
    fn start_delete(&mut self) {
        let Some(doc) = &self.doc else { return };
        let Some(line) = doc.remark_line(self.doc_sel, self.item_sel) else {
            self.notice = self.no_remark_notice("delete");
            return;
        };
        let original = doc.lines[line - 1].clone();
        // Refusals (an answered remark) show before any prompt.
        if let Err(e) = doc.remove_remark(line, &original) {
            self.notice = e;
            return;
        }
        if self.confirm_delete {
            self.notice =
                format!("delete \"^^^ {}\"?", short(doc::remark_text(&original)));
            self.confirm = Some(Pending::Delete(line, original));
        } else {
            self.delete_remark(line, &original);
        }
    }

    fn delete_remark(&mut self, line: usize, original: &str) {
        let Some(doc) = &self.doc else { return };
        let content = match doc.remove_remark(line, original) {
            Ok(content) => content,
            Err(e) => {
                self.notice = e;
                return;
            }
        };
        match self.write_doc(&content) {
            Ok(()) => {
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
    fn no_remark_notice(&self, verb: &str) -> String {
        let items_have_remarks = self.item_sel.is_none()
            && self.doc.as_ref().is_some_and(|doc| {
                matches!(
                    doc.blocks.get(self.doc_sel).map(|b| &b.md.kind),
                    Some(md::DocKind::List { items })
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
        let Some(doc) = &self.doc else { return Ok(()) };
        let _lock = ProjectLock::acquire(&self.root)?;
        write_atomic(&doc.path, content)
    }

    /// Live reload: the open file when its stamp changed, the browser list
    /// when a watched directory changed.
    fn tick(&mut self) {
        self.reload_doc(false);
        if self.browser.stale() {
            self.browser = Browser::load(&self.root);
            self.refresh_items();
        }
    }

    fn reload_doc(&mut self, force: bool) {
        let Some(doc) = &self.doc else { return };
        let changed = std::fs::metadata(&doc.path)
            .map(|m| stamp(&m) != doc.stamp)
            .unwrap_or(true);
        if !changed && !force {
            return;
        }
        let anchor = doc.anchor(self.doc_sel);
        // The compose target must survive byte-identically, or the comment
        // is aimed at stale content: cancel rather than misplace it.
        let target = self.composer.as_ref().map(|c| c.span.clone());
        let path = doc.path.clone();
        match Doc::open(&path) {
            Ok(new) => {
                if let (Some(composer), Some(span)) = (&mut self.composer, target) {
                    // An edit holds while its line still reads the same.
                    let found = if let Some((line, original)) = &composer.edit {
                        (new.lines.get(line - 1) == Some(original))
                            .then_some((composer.block, composer.item))
                    } else {
                        match composer.item {
                            // An item target: any list item with the same span.
                            Some(_) => (0..new.blocks.len()).find_map(|b| {
                                let md::DocKind::List { items } =
                                    &new.blocks[b].md.kind
                                else {
                                    return None;
                                };
                                items
                                    .iter()
                                    .position(|it| (it.line..=it.end) == span)
                                    .map(|i| (b, Some(i)))
                            }),
                            None => new
                                .blocks
                                .iter()
                                .position(|b| b.md.lines == span)
                                .map(|b| (b, None)),
                        }
                    };
                    match found {
                        Some((block, item)) => {
                            composer.block = block;
                            composer.item = item;
                        }
                        None => {
                            self.composer = None;
                            self.draft = None;
                            self.notice =
                                "target block changed on disk — comment cancelled"
                                    .to_string();
                        }
                    }
                }
                if self.composer.is_none() && changed && !force {
                    self.notice = "file changed on disk — reloaded".to_string();
                }
                let doc_sel = new.reanchor(anchor, self.doc_sel);
                // Item mode survives while the block is still a list.
                self.item_sel = match (
                    &new.blocks.get(doc_sel).map(|b| &b.md.kind),
                    self.item_sel,
                ) {
                    (Some(md::DocKind::List { items }), Some(i))
                        if !items.is_empty() =>
                    {
                        Some(i.min(items.len() - 1))
                    }
                    _ => None,
                };
                self.doc = Some(new);
                self.doc_sel = doc_sel;
            }
            Err(_) => {
                self.notice = "file disappeared — closed".to_string();
                self.doc = None;
                self.composer = None;
            }
        }
    }
}

fn stamp(meta: &std::fs::Metadata) -> (u128, u64) {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    (mtime, meta.len())
}

fn short(text: &str) -> String {
    let taken: String = text.chars().take(40).collect();
    if text.chars().count() > 40 {
        format!("{taken}…")
    } else {
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Palette;
    use crate::tui::browser::{Browser, Entry, Group};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn doc() -> Doc {
        Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            "# Current Task Context: x\n\na paragraph\n",
        )
        .unwrap()
    }

    fn app(doc: Doc, items: Vec<FlatItem>) -> App {
        App {
            root: std::path::PathBuf::from("."),
            theme: Theme::resolve(&Palette::default()).unwrap(),
            browser: Browser::with_entries(Vec::new()),
            items,
            browser_sel: 0,
            doc: Some(doc),
            doc_sel: 1,
            item_sel: None,
            scroll: Default::default(),
            page: Default::default(),
            block_tops: Default::default(),
            show_done: false,
            focus: Focus::Doc,
            composer: None,
            draft: None,
            notice: String::new(),
            confirm: None,
            confirm_delete: true,
            confirm_quit: true,
            help: false,
            quit: false,
        }
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn file(group: Group, label: &str) -> FlatItem {
        FlatItem {
            group,
            entry: Some(Entry {
                path: std::path::PathBuf::from(format!("specs/{label}.md")),
                label: label.to_string(),
                group,
                status: None,
                read_only: group == Group::Done,
            }),
        }
    }

    #[test]
    fn esc_keeps_draft_and_same_block_reopens_it() {
        let mut app = app(doc(), vec![file(Group::Specs, "ctx")]);
        app.start_compose();
        let composer = app.composer.as_mut().unwrap();
        for c in "check this".chars() {
            composer.input.handle(key(KeyCode::Char(c)));
        }
        // Esc closes the modal but keeps the text.
        app.on_compose_key(key(KeyCode::Esc));
        assert!(app.composer.is_none());
        assert!(app.draft.is_some());
        // Reopening the same block restores the draft.
        app.start_compose();
        assert_eq!(app.composer.as_ref().unwrap().input.text(), "check this");
        // A different block starts fresh.
        app.doc_sel = 0;
        app.start_compose();
        assert_eq!(app.composer.as_ref().unwrap().input.text(), "");
    }

    #[test]
    fn item_mode_walks_items_and_composes_on_one() {
        let doc = Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            "## Plan\n\n- [ ] one\n- [ ] two\n\ntail\n",
        )
        .unwrap();
        let mut app = app(doc, vec![file(Group::Specs, "ctx")]);
        // `>` on a non-list block refuses with a notice.
        app.doc_sel = 0;
        app.on_key(key(KeyCode::Char('>')));
        assert_eq!(app.item_sel, None);
        app.doc_sel = 1;
        app.on_key(key(KeyCode::Char('>')));
        assert_eq!(app.item_sel, Some(0));
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.item_sel, Some(1));
        app.on_key(key(KeyCode::Char('c')));
        let composer = app.composer.as_ref().unwrap();
        assert_eq!((composer.item, composer.quote.as_str()), (Some(1), "two"));
        assert_eq!(composer.span, 4..=4);
        app.on_compose_key(key(KeyCode::Esc));
        // Past the last item: leaves the list onto the next block.
        app.on_key(key(KeyCode::Down));
        assert_eq!((app.item_sel, app.doc_sel), (None, 2));
        // Esc leaves item mode before it leaves the view.
        app.doc_sel = 1;
        app.on_key(key(KeyCode::Right));
        app.on_key(key(KeyCode::Esc));
        assert_eq!((app.item_sel, app.focus), (None, Focus::Doc));
    }

    #[test]
    fn e_and_c_reopen_a_remark_with_its_text() {
        let doc = Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            "para\n\n^^^ block note\n\n- one\n  ^^^ item note\n",
        )
        .unwrap();
        let mut app = app(doc, vec![file(Group::Specs, "ctx")]);
        // `c` on a `^^^` block edits it, quoting the block above.
        app.doc_sel = 1;
        app.on_key(key(KeyCode::Char('c')));
        let composer = app.composer.as_ref().unwrap();
        assert_eq!(composer.input.text(), "block note");
        assert_eq!(composer.quote, "para");
        assert_eq!(composer.edit, Some((3, "^^^ block note".to_string())));
        app.on_compose_key(key(KeyCode::Esc));
        // `e` in item mode edits the item's remark.
        app.doc_sel = 2;
        app.on_key(key(KeyCode::Char('>')));
        app.on_key(key(KeyCode::Char('e')));
        let composer = app.composer.as_ref().unwrap();
        assert_eq!(composer.input.text(), "item note");
        assert_eq!(composer.edit, Some((6, "  ^^^ item note".to_string())));
        app.on_compose_key(key(KeyCode::Esc));
        // `e` on a paragraph edits the remark right under it.
        app.item_sel = None;
        app.doc_sel = 0;
        app.on_key(key(KeyCode::Char('e')));
        let composer = app.composer.as_ref().unwrap();
        assert_eq!(
            (composer.quote.as_str(), composer.input.text().as_str()),
            ("para", "block note")
        );
        app.on_compose_key(key(KeyCode::Esc));
        // A list whose items hold the remarks points at item mode.
        app.doc_sel = 2;
        app.on_key(key(KeyCode::Char('e')));
        assert!(app.composer.is_none());
        assert_eq!(app.notice, "pick an item with → to edit its remark");
    }

    #[test]
    fn c_reopens_an_open_remark_and_follows_up_after_an_answer() {
        let doc = Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            "- one\n  ^^^ open\n- two\n  ^^^ asked\n  &&& answered\n\nplain\n",
        )
        .unwrap();
        let mut app = app(doc, vec![file(Group::Specs, "ctx")]);
        app.doc_sel = 0;
        app.on_key(key(KeyCode::Char('>')));
        app.on_key(key(KeyCode::Char('c')));
        let composer = app.composer.as_ref().unwrap();
        assert_eq!(composer.edit, Some((2, "  ^^^ open".to_string())));
        app.on_compose_key(key(KeyCode::Esc));
        // Answered: `c` adds a follow-up, `e` still rewords the question.
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Char('c')));
        assert_eq!(app.composer.as_ref().unwrap().edit, None);
        app.on_compose_key(key(KeyCode::Esc));
        app.on_key(key(KeyCode::Char('e')));
        assert_eq!(
            app.composer.as_ref().unwrap().edit,
            Some((4, "  ^^^ asked".to_string()))
        );
        app.on_compose_key(key(KeyCode::Esc));
        // No remark: a plain new comment.
        app.item_sel = None;
        app.doc_sel = 1;
        app.on_key(key(KeyCode::Char('c')));
        assert_eq!(app.composer.as_ref().unwrap().edit, None);
    }

    /// An app on a real file in a temp project, for keys that write.
    fn app_on_disk(content: &str) -> (tempfile::TempDir, App) {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("specs")).unwrap();
        let path = tmp.path().join("specs/ctx.md");
        std::fs::write(&path, content).unwrap();
        let mut app =
            app(Doc::open(&path).unwrap(), vec![file(Group::Specs, "ctx")]);
        app.root = tmp.path().to_path_buf();
        (tmp, app)
    }

    #[test]
    fn d_deletes_a_remark_after_confirming() {
        let (tmp, mut app) =
            app_on_disk("- one\n  ^^^ first\n  ^^^ second\n- two\n");
        let path = tmp.path().join("specs/ctx.md");
        app.doc_sel = 0;
        app.on_key(key(KeyCode::Char('>')));
        // `n` keeps it, and `j` is ignored while the box is open.
        app.on_key(key(KeyCode::Char('d')));
        assert_eq!(
            app.confirm,
            Some(Pending::Delete(3, "  ^^^ second".to_string()))
        );
        app.on_key(key(KeyCode::Char('j')));
        assert!(app.confirm.is_some());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "- one\n  ^^^ first\n  ^^^ second\n- two\n"
        );
        app.on_key(key(KeyCode::Char('n')));
        assert_eq!((app.confirm.is_none(), app.notice.as_str()), (true, "kept"));
        // Esc cancels the same way.
        app.on_key(key(KeyCode::Char('d')));
        app.on_key(key(KeyCode::Esc));
        assert_eq!((app.confirm.is_none(), app.notice.as_str()), (true, "kept"));
        // `y` deletes the item's last remark; again clears the next one.
        app.on_key(key(KeyCode::Char('d')));
        app.on_key(key(KeyCode::Char('y')));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "- one\n  ^^^ first\n- two\n"
        );
        assert_eq!(app.notice, "remark deleted");
        app.confirm_delete = false;
        app.on_key(key(KeyCode::Char('d')));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "- one\n- two\n");
        app.on_key(key(KeyCode::Char('d')));
        assert_eq!(app.notice, "no ^^^ remark here to delete");
        // In the files pane, `d` still folds the done archive.
        app.focus = Focus::Browser;
        app.on_key(key(KeyCode::Char('d')));
        assert!(app.show_done);
    }

    #[test]
    fn q_and_esc_ask_before_quitting() {
        let mut app = app(doc(), vec![file(Group::Specs, "ctx")]);
        app.focus = Focus::Browser;
        // `q` asks; `j` moves nothing while the box is open.
        app.on_key(key(KeyCode::Char('q')));
        assert_eq!(
            (app.quit, app.confirm.clone(), app.notice.as_str()),
            (false, Some(Pending::Quit), "quit? y / n")
        );
        let sel = app.browser_sel;
        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(
            (
                app.quit,
                app.confirm.clone(),
                app.browser_sel,
                app.notice.as_str()
            ),
            (false, Some(Pending::Quit), sel, "quit? y / n")
        );
        // `n` closes it with the old notice.
        app.on_key(key(KeyCode::Char('n')));
        assert_eq!(
            (app.quit, app.confirm.is_none(), app.notice.as_str()),
            (false, true, "staying")
        );
        // Esc on the files pane asks too, and Esc cancels the box.
        app.on_key(key(KeyCode::Esc));
        assert_eq!(app.confirm, Some(Pending::Quit));
        app.on_key(key(KeyCode::Esc));
        assert_eq!(
            (app.quit, app.confirm.is_none(), app.notice.as_str()),
            (false, true, "staying")
        );
        // It asks again, and `y` quits.
        app.on_key(key(KeyCode::Esc));
        app.on_key(key(KeyCode::Char('y')));
        assert!(app.quit);
        assert!(app.confirm.is_none());
    }

    #[test]
    fn esc_still_leaves_the_view_before_it_asks() {
        let mut app = app(doc(), vec![file(Group::Specs, "ctx")]);
        app.focus = Focus::Doc;
        app.on_key(key(KeyCode::Esc));
        assert_eq!((app.focus, app.confirm.is_none()), (Focus::Browser, true));
        // Now it would quit: the next Esc asks.
        app.on_key(key(KeyCode::Esc));
        assert_eq!(app.confirm, Some(Pending::Quit));
    }

    #[test]
    fn ctrl_c_quits_at_once() {
        let mut app = app(doc(), vec![file(Group::Specs, "ctx")]);
        app.focus = Focus::Browser;
        // Even with a quit prompt open, Ctrl-C leaves without asking.
        app.on_key(key(KeyCode::Char('q')));
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.quit);
    }

    #[test]
    fn confirm_quit_off_quits_at_once() {
        let mut q = app(doc(), vec![file(Group::Specs, "ctx")]);
        q.confirm_quit = false;
        q.focus = Focus::Browser;
        q.on_key(key(KeyCode::Char('q')));
        assert!(q.quit && q.confirm.is_none());
        // Esc on the files pane takes the same shortcut.
        let mut esc = app(doc(), vec![file(Group::Specs, "ctx")]);
        esc.confirm_quit = false;
        esc.focus = Focus::Browser;
        esc.on_key(key(KeyCode::Esc));
        assert!(esc.quit);
    }

    #[test]
    fn r_t_s_jump_to_their_group_from_either_pane() {
        let items = vec![
            FlatItem {
                group: Group::Tracks,
                entry: None,
            },
            file(Group::Tracks, "insights"),
            FlatItem {
                group: Group::Tasks,
                entry: None,
            },
            file(Group::Tasks, "0043-tui-viewer"),
            FlatItem {
                group: Group::Specs,
                entry: None,
            },
            file(Group::Specs, "ctx"),
        ];
        let mut app = app(doc(), items);
        let label = |app: &App| {
            app.items[app.browser_sel]
                .entry
                .as_ref()
                .unwrap()
                .label
                .clone()
        };
        app.on_key(key(KeyCode::Char('s')));
        assert_eq!(
            (label(&app), app.focus),
            ("ctx".to_string(), Focus::Browser)
        );
        app.on_key(key(KeyCode::Char('t')));
        assert_eq!(label(&app), "0043-tui-viewer");
        app.focus = Focus::Doc;
        app.on_key(key(KeyCode::Char('r')));
        assert_eq!(
            (label(&app), app.focus),
            ("insights".to_string(), Focus::Browser)
        );
    }

    #[test]
    fn group_jump_lands_on_first_entry_of_next_group() {
        let items = vec![
            FlatItem {
                group: Group::Specs,
                entry: None,
            },
            file(Group::Specs, "ctx"),
            file(Group::Specs, "overview"),
            FlatItem {
                group: Group::Tasks,
                entry: None,
            },
            file(Group::Tasks, "0043-tui-viewer"),
            FlatItem {
                group: Group::Done,
                entry: None,
            },
            file(Group::Done, "0042-call-log"),
        ];
        let mut app = app(doc(), items);
        app.focus = Focus::Browser;
        app.browser_sel = 2;
        app.jump_group(1);
        assert_eq!(
            app.items[app.browser_sel].entry.as_ref().unwrap().label,
            "0043-tui-viewer"
        );
        app.jump_group(-1);
        assert_eq!(
            app.items[app.browser_sel].entry.as_ref().unwrap().label,
            "ctx"
        );
        // Beyond the last group: stays.
        app.browser_sel = 5;
        app.jump_group(1);
        assert_eq!(app.browser_sel, 5);
        // `]` jumps from the view too, focusing the files.
        app.browser_sel = 1;
        app.focus = Focus::Doc;
        app.on_key(key(KeyCode::Char(']')));
        assert_eq!((app.browser_sel, app.focus), (4, Focus::Browser));
    }

    #[test]
    fn arrows_walk_between_panes() {
        let doc = Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            "para\n\n- one\n- two\n",
        )
        .unwrap();
        let mut app = app(doc, vec![file(Group::Specs, "ctx")]);
        app.focus = Focus::Browser;
        app.on_key(key(KeyCode::Left));
        assert_eq!(app.focus, Focus::Browser);
        app.on_key(key(KeyCode::Right));
        assert_eq!(app.focus, Focus::Doc);
        // → steps into the list, ← steps out, ← again goes to the files.
        app.on_key(key(KeyCode::Right));
        assert_eq!(app.item_sel, Some(0));
        app.on_key(key(KeyCode::Char('h')));
        assert_eq!((app.item_sel, app.focus), (None, Focus::Doc));
        app.on_key(key(KeyCode::Left));
        assert_eq!(app.focus, Focus::Browser);
    }

    #[test]
    fn page_keys_move_a_page_of_blocks() {
        let content = (0..6).map(|i| format!("p{i}\n\n")).collect::<String>();
        let doc = Doc::from_content(std::path::Path::new("specs/ctx.md"), &content)
            .unwrap();
        let mut app = app(doc, vec![file(Group::Specs, "ctx")]);
        app.doc_sel = 0;
        // Before a draw: one step.
        app.on_key(key(KeyCode::PageDown));
        assert_eq!(app.doc_sel, 1);
        // Block 3 is tall (rows 9..19); a page is 5 rows.
        *app.block_tops.borrow_mut() = vec![0, 3, 6, 9, 20, 22];
        app.page.set((0, 5));
        app.on_key(key(KeyCode::PageDown));
        assert_eq!(app.doc_sel, 2); // from row 3, the last block by row 8
        app.on_key(key(KeyCode::PageDown));
        assert_eq!(app.doc_sel, 3);
        app.on_key(key(KeyCode::PageDown));
        assert_eq!(app.doc_sel, 4); // nothing starts by row 14: one block anyway
        app.on_key(key(KeyCode::PageDown));
        app.on_key(key(KeyCode::PageDown));
        assert_eq!(app.doc_sel, 5); // clamped
        app.on_key(key(KeyCode::PageUp));
        assert_eq!(app.doc_sel, 4); // from row 22, the first block from row 17
        app.on_key(key(KeyCode::PageUp));
        assert_eq!(app.doc_sel, 3);
        app.on_key(key(KeyCode::PageUp));
        assert_eq!(app.doc_sel, 2); // from row 9, the first block from row 4
    }

    #[test]
    fn page_keys_move_a_page_of_files() {
        let mut items = vec![FlatItem {
            group: Group::Tasks,
            entry: None,
        }];
        items.extend((0..4).map(|i| file(Group::Tasks, &format!("t{i}"))));
        items.push(FlatItem {
            group: Group::Specs,
            entry: None,
        });
        items.extend((0..4).map(|i| file(Group::Specs, &format!("s{i}"))));
        let mut app = app(doc(), items);
        app.focus = Focus::Browser;
        app.browser_sel = 1;
        app.page.set((4, 0));
        app.on_key(key(KeyCode::PageDown));
        assert_eq!(app.browser_sel, 6); // row 5 is a header: lands on s0
        app.on_key(key(KeyCode::PageDown));
        assert_eq!(app.browser_sel, 9); // clamped to the last file
        app.on_key(key(KeyCode::PageUp));
        assert_eq!(app.browser_sel, 4); // row 5 is a header: lands on t3
        app.on_key(key(KeyCode::PageUp));
        assert_eq!(app.browser_sel, 1); // row 0 is a header: back to t0
        app.on_key(key(KeyCode::PageUp));
        assert_eq!(app.browser_sel, 1); // already the first file
    }
}

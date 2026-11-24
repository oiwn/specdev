//! The files pane: the grouped list of spec files. Owner: coder (task 0048).
//!
//! The pane owns its rows, its cursor, the done fold, and the row count of
//! its last draw (what PageUp/PageDown move by). The model pushes the
//! browser to it with `set_browser` and applies the `Msg`s its keys return;
//! a cursor that lands on another file asks for a preview.

use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, Key, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::layout::Rect;
use tuirealm::ratatui::style::Style;
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{List, ListItem, ListState};
use tuirealm::state::{State, StateValue};

use crate::task::Status;

use super::app::{Msg, pane_block, quit_now};
use super::browser::{Browser, FlatItem, Group};
use super::theme::Theme;

pub struct FilesPane {
    props: Props,
    theme: Theme,
    /// Rows in display order: a group header, then its files.
    items: Vec<FlatItem>,
    /// The file under the cursor.
    sel: usize,
    /// The `done/` archive is folded unless toggled open with `d`.
    show_done: bool,
    /// Archived files, counted whether or not they are shown: the number in
    /// the done header.
    done: usize,
    /// Visible rows of the pane, from the last draw; PageUp/PageDown move by
    /// these.
    rows: u16,
}

impl FilesPane {
    pub fn new(theme: Theme) -> Self {
        Self {
            props: Props::default(),
            theme,
            items: Vec::new(),
            sel: 0,
            show_done: false,
            done: 0,
            rows: 0,
        }
    }

    /// Focused, or still drawn as the active pane under a popup: the model
    /// sets `AlwaysActive` on the pane a popup opened over.
    fn active(&self) -> bool {
        [Attribute::Focus, Attribute::AlwaysActive]
            .into_iter()
            .any(|attr| matches!(self.props.get(attr), Some(AttrValue::Flag(true))))
    }

    /// The rows to show, from the browser (at start, after a `d`, after a
    /// directory changed). The cursor stays on the same file, else on the
    /// nearest file before it; a cursor that had to move asks for a preview.
    pub fn set_browser(&mut self, browser: &Browser) -> Option<Msg> {
        let current = self
            .items
            .get(self.sel)
            .and_then(|i| i.entry.as_ref())
            .map(|e| (e.path.clone(), e.group));
        self.items = browser.flat(self.show_done);
        self.done = browser
            .entries
            .iter()
            .filter(|e| e.group == Group::Done)
            .count();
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
            Some(i) if same.is_some() => self.sel = i,
            Some(i) => {
                self.sel = i;
                return self.preview();
            }
            None => self.sel = 0,
        }
        None
    }

    /// `d`: fold or unfold the done archive. The model follows with
    /// `set_browser`, which drops or adds the archived rows.
    pub fn toggle_done(&mut self) {
        self.show_done = !self.show_done;
    }

    /// `r`/`t`/`s`: cursor to the first file of the group, or a notice when
    /// the project has none.
    pub fn jump_to(&mut self, group: Group) -> Option<Msg> {
        match self
            .items
            .iter()
            .position(|i| i.group == group && i.entry.is_some())
        {
            Some(i) => {
                self.sel = i;
                self.preview()
            }
            None => Some(Msg::Notice(format!("no {} files", group.title()))),
        }
    }

    /// `[`/`]`: first file of the previous/next group in display order
    /// (tracks, tasks, specs, done). Groups are contiguous in `flat()`: the
    /// first entry of each is its start.
    pub fn jump_group(&mut self, delta: i32) -> Option<Msg> {
        let current = self
            .items
            .get(self.sel)
            .map(|i| i.group)
            .or_else(|| self.items.first().map(|i| i.group))?;
        let mut starts: Vec<(Group, usize)> = Vec::new();
        for (i, item) in self.items.iter().enumerate() {
            if item.entry.is_some()
                && starts.last().is_none_or(|(g, _)| *g != item.group)
            {
                starts.push((item.group, i));
            }
        }
        let pos = starts.iter().position(|(g, _)| *g == current)?;
        let next = pos as i32 + delta;
        if !(0..starts.len() as i32).contains(&next) {
            return None;
        }
        self.sel = starts[next as usize].1;
        self.preview()
    }

    /// Wide enough for the longest visible row, never more than a quarter of
    /// the screen: the document is what's being read.
    pub fn width(&self, total: u16) -> u16 {
        let longest = self
            .items
            .iter()
            .filter_map(|i| i.entry.as_ref())
            .map(|e| {
                let status = e.status.as_ref().map_or(0, |s| s.chars().count() + 3);
                e.label.chars().count() + status
            })
            .max()
            .unwrap_or(0);
        // pointer (2) + borders (2) + a column of air.
        let want = u16::try_from(longest + 5).unwrap_or(u16::MAX);
        want.clamp(18, (total / 4).max(18))
    }

    fn group_header(&self, group: Group) -> String {
        if group != Group::Done {
            return format!("── {} ", group.title());
        }
        let fold = if self.show_done { "▾" } else { "▸ d" };
        format!("── done ({}) {fold} ", self.done)
    }

    /// The file under the cursor is always the one shown.
    fn preview(&self) -> Option<Msg> {
        self.items
            .get(self.sel)
            .and_then(|i| i.entry.as_ref())
            .map(|e| Msg::Preview(e.path.clone()))
    }

    fn move_selection(&mut self, delta: i32) -> Option<Msg> {
        let len = self.items.len() as i32;
        if len == 0 {
            return None;
        }
        let mut i = self.sel as i32;
        loop {
            i += delta;
            if !(0..len).contains(&i) {
                return None;
            }
            if self.items[i as usize].entry.is_some() {
                self.sel = i as usize;
                return self.preview();
            }
        }
    }

    /// PageUp/PageDown: one page of files, using the row count of the last
    /// draw. Before any draw it is a single step.
    fn page(&mut self, delta: i32) -> Option<Msg> {
        let len = self.items.len() as i32;
        if len == 0 || self.rows == 0 {
            return self.move_selection(delta);
        }
        let target =
            (self.sel as i32 + delta * self.rows as i32).clamp(0, len - 1) as usize;
        // Land on a file: onward past headers, else back toward the cursor.
        let file = |i: &usize| self.items[*i].entry.is_some();
        let found = if delta > 0 {
            (target..self.items.len())
                .find(file)
                .or_else(|| (self.sel..target).rev().find(file))
        } else {
            (0..=target)
                .rev()
                .find(file)
                .or_else(|| (target..self.sel).find(file))
        };
        match found {
            Some(i) if i != self.sel => {
                self.sel = i;
                self.preview()
            }
            _ => None,
        }
    }
}

impl Component for FilesPane {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let theme = &self.theme;
        let active = self.active();
        let mut rows: Vec<ListItem> = Vec::new();
        // Spacer rows shift display rows away from `items` indices.
        let mut selected_row = None;
        let mut last_group: Option<Group> = None;
        for (i, item) in self.items.iter().enumerate() {
            match &item.entry {
                None => {
                    if last_group.is_some() {
                        rows.push(ListItem::new(""));
                    }
                    rows.push(ListItem::new(Line::styled(
                        self.group_header(item.group),
                        theme.heading,
                    )));
                    last_group = Some(item.group);
                }
                Some(entry) => {
                    let selected = i == self.sel;
                    if selected {
                        selected_row = Some(rows.len());
                    }
                    let pointer = if selected { "▶ " } else { "  " };
                    let mut line =
                        vec![Span::raw(pointer), Span::raw(entry.label.clone())];
                    if let Some(status) = &entry.status {
                        line.push(Span::raw(" "));
                        line.push(Span::styled(
                            format!("({status})"),
                            status_style(theme, status),
                        ));
                    }
                    let style = if entry.read_only {
                        theme.muted
                    } else {
                        Style::new()
                    };
                    rows.push(ListItem::new(Line::from(line).style(style)));
                }
            }
        }
        let mut state = ListState::default();
        state.select(selected_row);
        let block = pane_block(" files ", active, theme);
        // The layout data the page keys read, written by the draw that owns it.
        self.rows = block.inner(area).height;
        let list = List::new(rows).block(block).highlight_style(if active {
            theme.selection_bar
        } else {
            theme.selection
        });
        f.render_stateful_widget(list, area, &mut state);
    }

    fn query<'a>(&'a self, attr: Attribute) -> Option<QueryResult<'a>> {
        self.props.get_for_query(attr)
    }

    fn attr(&mut self, attr: Attribute, value: AttrValue) {
        self.props.set(attr, value);
    }

    /// The cursor's row: a header's index while the cursor crosses it.
    fn state(&self) -> State {
        State::Single(StateValue::Usize(self.sel))
    }

    fn perform(&mut self, cmd: Cmd) -> CmdResult {
        CmdResult::Invalid(cmd)
    }
}

impl AppComponent<Msg, NoUserEvent> for FilesPane {
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        let Event::Keyboard(key) = ev else {
            return None;
        };
        if let Some(msg) = quit_now(*key) {
            return Some(msg);
        }
        match key.code {
            Key::Char('q') => Some(Msg::Quit),
            Key::Esc => Some(Msg::EscFiles),
            Key::Tab => Some(Msg::SwitchPane),
            Key::Char('?') => Some(Msg::ShowHelp),
            Key::Char('d') => Some(Msg::ToggleDone),
            Key::Char('r') => Some(Msg::JumpTo(Group::Tracks)),
            Key::Char('t') => Some(Msg::JumpTo(Group::Tasks)),
            Key::Char('s') => Some(Msg::JumpTo(Group::Specs)),
            Key::Char('[') => Some(Msg::JumpGroup(-1)),
            Key::Char(']') => Some(Msg::JumpGroup(1)),
            Key::Up | Key::Char('k') => self.move_selection(-1),
            Key::Down | Key::Char('j') => self.move_selection(1),
            Key::PageUp => self.page(-1),
            Key::PageDown => self.page(1),
            // The model focuses the view only when a file is open.
            Key::Right | Key::Char('l') | Key::Enter | Key::Char('g') => {
                Some(Msg::FocusView)
            }
            Key::Char('c') => Some(Msg::ComposeCursor),
            Key::Char('e') => Some(Msg::EditCursor),
            // `>` and `<` act on list items in the view; ← has nowhere left to go.
            Key::Char('>') | Key::Char('<') | Key::Left | Key::Char('h') => None,
            _ => None,
        }
    }
}

fn status_style(theme: &Theme, status: &str) -> Style {
    match status.split('/').next().and_then(|s| s.parse().ok()) {
        Some(Status::InProgress) => theme.checkbox_open,
        Some(Status::Approval) => theme.answer,
        Some(Status::Ready) => theme.code,
        Some(Status::Blocked) => theme.remark,
        _ => theme.muted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Palette;
    use crate::tui::browser::Entry;
    use std::path::PathBuf;
    use tuirealm::event::KeyEvent;
    use tuirealm::ratatui::Terminal;
    use tuirealm::ratatui::backend::TestBackend;
    use tuirealm::ratatui::buffer::Buffer;
    use tuirealm::ratatui::style::Modifier;

    fn file(group: Group, label: &str) -> Entry {
        Entry {
            path: PathBuf::from(format!("specs/{label}.md")),
            label: label.to_string(),
            group,
            status: None,
            read_only: group == Group::Done,
        }
    }

    /// A file with a task status, as open tasks are listed.
    fn task(label: &str, status: &str) -> Entry {
        Entry {
            status: Some(status.to_string()),
            ..file(Group::Tasks, label)
        }
    }

    /// The focused pane on these entries, cursor on the first file.
    fn focused_pane(entries: Vec<Entry>) -> FilesPane {
        let mut pane = FilesPane::new(Theme::resolve(&Palette::default()).unwrap());
        pane.attr(Attribute::Focus, AttrValue::Flag(true));
        pane.set_browser(&Browser::with_entries(entries));
        pane
    }

    /// Entries of the specs group.
    fn specs(labels: &[&str]) -> Vec<Entry> {
        labels.iter().map(|l| file(Group::Specs, l)).collect()
    }

    fn key(code: Key) -> Event<NoUserEvent> {
        Event::Keyboard(KeyEvent::from(code))
    }

    fn preview(label: &str) -> Option<Msg> {
        Some(Msg::Preview(PathBuf::from(format!("specs/{label}.md"))))
    }

    /// Draw `pane` on a `width` × `height` area: the cells and the text by row.
    fn drawn(
        pane: &mut FilesPane,
        width: u16,
        height: u16,
    ) -> (Buffer, Vec<String>) {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| pane.view(f, f.area())).unwrap();
        let buffer = term.backend().buffer().clone();
        let rows = (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        (buffer, rows)
    }

    #[test]
    fn keys_become_messages() {
        let mut pane = focused_pane(specs(&["ctx"]));
        let cases = vec![
            (Key::Char('q'), Some(Msg::Quit)),
            (Key::Esc, Some(Msg::EscFiles)),
            (Key::Tab, Some(Msg::SwitchPane)),
            (Key::Char('?'), Some(Msg::ShowHelp)),
            (Key::Char('d'), Some(Msg::ToggleDone)),
            (Key::Char('r'), Some(Msg::JumpTo(Group::Tracks))),
            (Key::Char('t'), Some(Msg::JumpTo(Group::Tasks))),
            (Key::Char('s'), Some(Msg::JumpTo(Group::Specs))),
            (Key::Char('['), Some(Msg::JumpGroup(-1))),
            (Key::Char(']'), Some(Msg::JumpGroup(1))),
            (Key::Right, Some(Msg::FocusView)),
            (Key::Char('l'), Some(Msg::FocusView)),
            (Key::Enter, Some(Msg::FocusView)),
            (Key::Char('g'), Some(Msg::FocusView)),
            (Key::Char('c'), Some(Msg::ComposeCursor)),
            (Key::Char('e'), Some(Msg::EditCursor)),
        ];
        for (code, expected) in cases {
            assert_eq!(pane.on(&key(code)), expected, "{code:?}");
        }
        // Nothing to act on in this pane.
        for code in [Key::Char('>'), Key::Char('<'), Key::Left, Key::Char('h')] {
            assert_eq!(pane.on(&key(code)), None, "{code:?}");
        }
        assert_eq!(pane.on(&Event::Tick), None);
        assert_eq!(pane.state(), State::Single(StateValue::Usize(1)));
    }

    #[test]
    fn the_cursor_skips_headers_and_previews_the_file() {
        // header, ctx, header, alpha
        let mut pane = focused_pane(vec![
            file(Group::Specs, "ctx"),
            file(Group::Tracks, "alpha"),
        ]);
        assert_eq!(pane.sel, 1, "the first file is selected from the start");
        assert_eq!(pane.on(&key(Key::Down)), preview("alpha"));
        assert_eq!(pane.sel, 3);
        // Past the end: nothing moves.
        assert_eq!(pane.on(&key(Key::Down)), None);
        assert_eq!(pane.sel, 3);
        assert_eq!(pane.on(&key(Key::Char('k'))), preview("ctx"));
        assert_eq!(pane.on(&key(Key::Up)), None);
        assert_eq!(
            (pane.sel, pane.state()),
            (1, State::Single(StateValue::Usize(1)))
        );
        // An empty project has nothing to move to.
        let mut empty = focused_pane(Vec::new());
        assert_eq!(empty.on(&key(Key::Down)), None);
        assert_eq!(empty.on(&key(Key::PageDown)), None);
        assert_eq!(empty.width(80), 18);
    }

    #[test]
    fn page_keys_move_a_page_of_files() {
        // header, t0..t3, header, s0..s3: ten rows, a page of four.
        let mut entries = Vec::new();
        for i in 0..4 {
            entries.push(file(Group::Tasks, &format!("t{i}")));
        }
        entries.extend(specs(&["s0", "s1", "s2", "s3"]));
        let mut pane = focused_pane(entries);
        // Before a draw: one step.
        assert_eq!(pane.on(&key(Key::PageDown)), preview("t1"));
        drawn(&mut pane, 40, 6);
        assert_eq!(pane.rows, 4);
        pane.sel = 1;
        assert_eq!(pane.on(&key(Key::PageDown)), preview("s0")); // row 5 is a header
        assert_eq!(pane.sel, 6);
        assert_eq!(pane.on(&key(Key::PageDown)), preview("s3")); // clamped to the last file
        assert_eq!(pane.on(&key(Key::PageUp)), preview("t3")); // row 5 is a header
        assert_eq!(pane.on(&key(Key::PageUp)), preview("t0")); // row 0 is a header
        assert_eq!(pane.sel, 1);
        // Already the first file.
        assert_eq!(pane.on(&key(Key::PageUp)), None);
        assert_eq!(pane.sel, 1);
    }

    #[test]
    fn done_is_folded_until_toggled() {
        let entries =
            vec![file(Group::Specs, "ctx"), file(Group::Done, "0001-old")];
        let mut pane = FilesPane::new(Theme::resolve(&Palette::default()).unwrap());
        // header, ctx, header — the archived file is not a row yet.
        pane.set_browser(&Browser::with_entries(entries.clone()));
        assert_eq!(pane.sel, 1);
        assert_eq!(
            pane.jump_to(Group::Done),
            Some(Msg::Notice("no done files".into()))
        );
        // `d` unfolds it; the cursor stays on its file.
        pane.toggle_done();
        assert_eq!(
            pane.set_browser(&Browser::with_entries(entries.clone())),
            None
        );
        assert_eq!(pane.jump_to(Group::Done), preview("0001-old"));
        // Folding again drops the row under the cursor: back to the file before it.
        pane.toggle_done();
        assert_eq!(
            pane.set_browser(&Browser::with_entries(entries)),
            preview("ctx")
        );
        // The fold is the pane's state: a new browser list respects it.
        pane.toggle_done();
        assert_eq!(
            pane.set_browser(&Browser::with_entries(specs(&["ctx"]))),
            None
        );
        assert!(pane.show_done);
    }

    #[test]
    fn a_new_browser_keeps_the_cursor_on_its_file() {
        let mut pane = focused_pane(specs(&["a", "b", "c"]));
        assert_eq!(pane.jump_to(Group::Specs), preview("a"));
        pane.sel = 3;
        // A file gone elsewhere in the list: same file, no re-preview.
        assert_eq!(
            pane.set_browser(&Browser::with_entries(specs(&["a", "c", "d"]))),
            None
        );
        assert_eq!(pane.sel, 2);
        // The file itself is gone: the nearest file before it.
        assert_eq!(
            pane.set_browser(&Browser::with_entries(specs(&["a", "d"]))),
            preview("d")
        );
        assert_eq!(pane.sel, 2);
        // Nearest file before it in the same group, else the first file of all.
        assert_eq!(
            pane.set_browser(&Browser::with_entries(vec![
                file(Group::Tracks, "insights"),
                file(Group::Specs, "a")
            ])),
            preview("a")
        );
        assert_eq!(pane.sel, 3);
        assert_eq!(
            pane.set_browser(&Browser::with_entries(vec![file(
                Group::Tracks,
                "insights"
            )])),
            preview("insights")
        );
        assert_eq!(pane.sel, 1);
        // An archived file, with the archive folded again: the file before it.
        let entries =
            vec![file(Group::Specs, "ctx"), file(Group::Done, "0001-old")];
        pane.toggle_done();
        pane.set_browser(&Browser::with_entries(entries.clone()));
        assert_eq!(pane.jump_to(Group::Done), preview("0001-old"));
        pane.toggle_done();
        assert_eq!(
            pane.set_browser(&Browser::with_entries(entries)),
            preview("ctx")
        );
        // An empty project: row zero, nothing to preview.
        assert_eq!(pane.set_browser(&Browser::with_entries(Vec::new())), None);
        assert_eq!(pane.sel, 0);
    }

    #[test]
    fn group_jumps_land_on_the_first_file_of_the_group() {
        let mut pane = focused_pane(vec![
            file(Group::Specs, "ctx"),
            file(Group::Specs, "overview"),
            file(Group::Tasks, "0043-tui-viewer"),
            file(Group::Done, "0042-call-log"),
        ]);
        assert_eq!(pane.jump_to(Group::Specs), preview("ctx"));
        pane.sel = 2;
        assert_eq!(pane.jump_group(1), preview("0043-tui-viewer"));
        assert_eq!(pane.sel, 4);
        assert_eq!(pane.jump_group(-1), preview("ctx"));
        assert_eq!(pane.sel, 1);
        // Beyond the last group: stays.
        pane.sel = 4;
        assert_eq!(pane.jump_group(1), None);
        assert_eq!(pane.sel, 4);
        // A group without files (done is folded): a notice.
        assert_eq!(
            pane.jump_to(Group::Done),
            Some(Msg::Notice("no done files".into()))
        );
        // From a header row, the group is the header's.
        pane.sel = 0;
        assert_eq!(pane.jump_group(1), preview("0043-tui-viewer"));
        // `r`/`t`/`s` from the keys.
        assert_eq!(
            pane.on(&key(Key::Char('s'))),
            Some(Msg::JumpTo(Group::Specs))
        );
    }

    #[test]
    fn the_bar_lands_on_the_selected_file() {
        // header, ctx, header, alpha
        let mut pane = focused_pane(vec![
            file(Group::Specs, "ctx"),
            file(Group::Tracks, "alpha"),
        ]);
        pane.sel = 3;
        let (buffer, _) = drawn(&mut pane, 60, 12);
        let bar = pane.theme.selection_bar.bg.unwrap();
        let row = (0..12)
            .find(|&y| buffer[(1, y)].bg == bar)
            .expect("a highlighted row");
        let text: String = (1..18).map(|x| buffer[(x, row)].symbol()).collect();
        assert!(text.contains("alpha"), "bar on `{text}`");
        assert!(buffer[(1, row)].modifier.contains(Modifier::BOLD));
        // Unfocused: the pointer row keeps the selection color as its foreground.
        pane.attr(Attribute::Focus, AttrValue::Flag(false));
        let (buffer, rows) = drawn(&mut pane, 60, 12);
        assert!(rows[0].contains('┌'), "a thin frame: {rows:#?}");
        assert!(
            (0..12).all(|y| buffer[(1, y)].bg != bar),
            "no bar without the focus"
        );
        assert_eq!(buffer[(1, row)].fg, pane.theme.selection.fg.unwrap());
        // The pane a popup opened over keeps the focused look.
        pane.attr(Attribute::AlwaysActive, AttrValue::Flag(true));
        let (buffer, rows) = drawn(&mut pane, 60, 12);
        assert!(rows[0].contains('┏'), "{rows:#?}");
        assert_eq!(buffer[(1, row)].bg, bar);
    }

    #[test]
    fn folded_done_shows_only_its_header() {
        let mut pane = FilesPane::new(Theme::resolve(&Palette::default()).unwrap());
        pane.set_browser(&Browser::with_entries(vec![
            file(Group::Specs, "ctx"),
            file(Group::Done, "0001-old"),
        ]));
        let (_, rows) = drawn(&mut pane, 80, 12);
        let plain = rows.join("\n");
        assert!(plain.contains("done (1)"));
        assert!(plain.contains("▸ d"));
        assert!(!plain.contains("0001-old"));
        // Unfolded: the archived file shows, muted because it is read-only.
        pane.toggle_done();
        pane.set_browser(&Browser::with_entries(vec![
            file(Group::Specs, "ctx"),
            file(Group::Done, "0001-old"),
        ]));
        let (buffer, rows) = drawn(&mut pane, 80, 12);
        assert!(rows.join("\n").contains("▾"));
        let old = rows.iter().position(|r| r.contains("0001-old")).unwrap();
        let x = rows[old].find("0001-old").unwrap() as u16;
        assert_eq!(buffer[(x, old as u16)].fg, pane.theme.muted.fg.unwrap());
    }

    #[test]
    fn rows_show_the_status_of_open_tasks() {
        // header, 0043 (selected), 0044
        let mut pane = focused_pane(vec![
            task("0043-tui-viewer", "in-progress/implement"),
            task("0044-other", "ready"),
        ]);
        let (buffer, rows) = drawn(&mut pane, 60, 12);
        let row = rows.iter().position(|r| r.contains("0044-other")).unwrap();
        assert!(rows[row].contains("  0044-other (ready)"), "{rows:#?}");
        // A status has its color: `ready` is code-colored.
        let x = rows[row].find("(ready").unwrap() as u16;
        assert_eq!(buffer[(x, row as u16)].fg, pane.theme.code.fg.unwrap());
        // The selected row carries the bar instead, all along the row.
        let selected = rows
            .iter()
            .position(|r| r.contains("▶ 0043-tui-viewer (in-progress/implement)"))
            .unwrap();
        assert_eq!(
            buffer[(x, selected as u16)].bg,
            pane.theme.selection_bar.bg.unwrap()
        );
    }

    #[test]
    fn width_fits_the_longest_row_up_to_a_quarter() {
        // The text of the row, plus pointer (2) + borders (2) + a column of air.
        let long = "a-very-long-file-name-here";
        let pane = focused_pane(specs(&[long, "ctx"]));
        assert_eq!(pane.width(200), 5 + long.len() as u16);
        assert_eq!(pane.width(80), 20, "a quarter of the screen");
        assert_eq!(pane.width(40), 18, "but never below 18");
        // A status is part of the row: " (status)".
        let pane = focused_pane(vec![task("a-task", "ready")]);
        assert_eq!(
            pane.width(200),
            5 + "a-task".len() as u16 + 3 + "ready".len() as u16
        );
        // Folded done files are not rows.
        let archived = "an-archived-task-with-a-long-name";
        let entries = vec![file(Group::Specs, "ctx"), file(Group::Done, archived)];
        let mut pane = focused_pane(entries.clone());
        assert_eq!(pane.width(200), 18);
        pane.toggle_done();
        pane.set_browser(&Browser::with_entries(entries));
        assert_eq!(pane.width(200), 5 + archived.len() as u16);
        // Nothing to show: the minimum.
        assert_eq!(FilesPane::new(pane.theme.clone()).width(200), 18);
    }
}

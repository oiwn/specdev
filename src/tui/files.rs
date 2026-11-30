//! The files pane: the grouped list of spec files. Owner: coder (task 0048).
//!
//! The pane owns its rows, its cursor, and the row count of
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

use specdev_api::task::{Stage, Status};

use super::app::{Msg, pane_block, quit_now};
use super::browser::{Browser, FlatItem, Group, Heading};
use super::theme::Theme;

const SCROLL_MARGIN: usize = 2;

pub struct FilesPane {
    props: Props,
    theme: Theme,
    /// Rows in display order: a group header, then its files.
    items: Vec<FlatItem>,
    /// The file under the cursor.
    sel: usize,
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

    /// The rows to show, from the browser (at start and after a directory
    /// changed). The cursor stays on the same file, else on the
    /// nearest file before it; a cursor that had to move asks for a preview.
    pub fn set_browser(&mut self, browser: &Browser) -> Option<Msg> {
        let current = self
            .items
            .get(self.sel)
            .and_then(|i| i.entry.as_ref())
            .map(|e| (e.path.clone(), e.group));
        self.items = browser.flat();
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
    /// (tracks, tasks, specs). Groups are contiguous in `flat()`: the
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
                let stage = stage_letter(e.status.as_deref()).map_or(0, |_| 2);
                // Stored rows add a dot and space, the id, and an optional stage.
                let dot = e.status.as_ref().map_or(0, |_| 2);
                let id = e.task_id.as_deref().map_or(0, |id| {
                    id.chars().count() + usize::from(!e.label.is_empty())
                });
                e.label.chars().count() + id + dot + stage
            })
            .max()
            .unwrap_or(0);
        // pointer (2) + borders (2) + a column of air.
        let want = u16::try_from(longest + 5).unwrap_or(u16::MAX);
        want.clamp(18, (total / 4).max(18))
    }

    fn group_header(&self, group: Group) -> String {
        format!("── {} ", group.title())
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
        let block = pane_block(" files ", active, theme);
        let row_width = block.inner(area).width as usize;
        let mut rows: Vec<ListItem> = Vec::new();
        let mut file_rows = Vec::new();
        // Spacer rows shift display rows away from `items` indices.
        let mut selected_row = None;
        let mut last_group: Option<Group> = None;
        for (i, item) in self.items.iter().enumerate() {
            match &item.entry {
                None => match item.heading {
                    Some(Heading::Done) => {
                        rows.push(ListItem::new(Line::styled(
                            "   done",
                            theme.muted.dim(),
                        )));
                    }
                    Some(Heading::Group) => {
                        if last_group.is_some() {
                            rows.push(ListItem::new(""));
                        }
                        rows.push(ListItem::new(Line::styled(
                            self.group_header(item.group),
                            theme.heading,
                        )));
                        last_group = Some(item.group);
                    }
                    None => {}
                },
                Some(entry) => {
                    let selected = i == self.sel;
                    file_rows.push(rows.len());
                    if selected {
                        selected_row = Some(rows.len());
                    }
                    let pointer = if selected { "▶ " } else { "  " };
                    let style = if selected && active {
                        theme.selection_bar
                    } else if entry.read_only {
                        theme.muted
                    } else {
                        Style::new()
                    };
                    let pointer_style = if selected && !active {
                        theme.selection
                    } else {
                        style
                    };
                    let accent = |span: Style| {
                        if selected && active {
                            theme.selection_bar.bg.map_or(span, |bg| span.bg(bg))
                        } else {
                            span
                        }
                    };
                    let mut line = vec![Span::styled(pointer, pointer_style)];
                    if entry.status.is_some() {
                        line.push(Span::styled(
                            "●",
                            accent(status_style(theme, entry.status.as_deref())),
                        ));
                        line.push(Span::styled(" ", style));
                    }
                    if let Some(id) = &entry.task_id {
                        line.push(Span::styled(id.clone(), accent(theme.muted)));
                        if !entry.label.is_empty() {
                            line.push(Span::styled(" ", style));
                            let stage = stage_letter(entry.status.as_deref());
                            let fixed = pointer.chars().count()
                                + 2
                                + id.chars().count()
                                + 1
                                + stage.map_or(0, |_| 2);
                            let label = ellipsize(
                                &entry.label,
                                row_width.saturating_sub(fixed),
                            );
                            line.push(Span::styled(label, style));
                        }
                    } else {
                        line.push(Span::styled(entry.label.clone(), style));
                    }
                    if let Some(letter) = stage_letter(entry.status.as_deref()) {
                        line.push(Span::styled(" ", style));
                        line.push(Span::styled(
                            letter.to_string(),
                            accent(theme.muted.dim()),
                        ));
                    }
                    rows.push(ListItem::new(Line::from(line)));
                }
            }
        }
        let mut state = ListState::default();
        state.select(selected_row);
        // The layout data the page keys read, written by the draw that owns it.
        self.rows = block.inner(area).height;
        if let Some(selected) = selected_row
            && self.rows > 0
        {
            let height = self.rows as usize;
            let mut above = selected.saturating_sub(SCROLL_MARGIN);
            let mut below = selected
                .saturating_add(SCROLL_MARGIN + 1)
                .saturating_sub(height);
            if let Some(at) = file_rows.iter().position(|&row| row == selected) {
                if let Some(&previous) =
                    at.checked_sub(1).and_then(|i| file_rows.get(i))
                {
                    above = above.min(previous);
                }
                if let Some(&next) = file_rows.get(at + 1) {
                    below =
                        below.max(next.saturating_add(1).saturating_sub(height));
                }
            }
            let offset = above.max(below).min(rows.len().saturating_sub(height));
            *state.offset_mut() = offset;
        }
        // Selection is painted into the row so the status dot keeps its own
        // foreground color; the pointer carries the unfocused accent.
        let list = List::new(rows).block(block).highlight_style(Style::new());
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
            Key::Char('r') => Some(Msg::JumpTo(Group::Tracks)),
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
            Key::Char('a') => Some(Msg::CommentTask),
            // `>` and `<` act on list items in the view; ← has nowhere left to go.
            Key::Char('>') | Key::Char('<') | Key::Left | Key::Char('h') => None,
            _ => None,
        }
    }
}

fn status_style(theme: &Theme, status: Option<&str>) -> Style {
    let status = status
        .and_then(|status| status.split('/').next().and_then(|s| s.parse().ok()));
    match status {
        Some(Status::Draft) => theme.task_draft,
        Some(Status::Ready) => theme.task_ready,
        Some(Status::InProgress) => theme.task_in_progress,
        Some(Status::Approval) => theme.task_approval,
        Some(Status::Blocked) => theme.task_blocked,
        Some(Status::Done) => theme.task_done.dim(),
        Some(Status::Dropped) => theme.task_dropped.dim(),
        None => theme.muted,
    }
}

fn stage_letter(status: Option<&str>) -> Option<char> {
    let (status, stage) = status?.split_once('/')?;
    if status.parse::<Status>().ok()? != Status::InProgress {
        return None;
    }
    let stage: Stage = stage.parse().ok()?;
    Some(match stage {
        Stage::Implement => 'i',
        Stage::Verify => 'v',
        Stage::Review => 'r',
        Stage::Fix => 'f',
    })
}

fn ellipsize(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut shortened: String = text.chars().take(width - 1).collect();
    shortened.push('…');
    shortened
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
            task_id: None,
            group,
            status: None,
            read_only: group == Group::Tasks,
        }
    }

    /// A stored task without a slug.
    fn task(id: &str, status: &str) -> Entry {
        Entry {
            path: PathBuf::from(format!("task:{id}")),
            label: String::new(),
            task_id: Some(id.to_string()),
            group: Group::Tasks,
            status: Some(status.to_string()),
            read_only: false,
        }
    }

    fn task_with_slug(id: &str, slug: &str, status: &str) -> Entry {
        Entry {
            label: slug.to_string(),
            ..task(id, status)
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

    fn column(row: &str, needle: &str) -> u16 {
        row[..row.find(needle).unwrap()].chars().count() as u16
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
            (Key::Char('r'), Some(Msg::JumpTo(Group::Tracks))),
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
        for code in [
            Key::Char('>'),
            Key::Char('<'),
            Key::Left,
            Key::Char('h'),
            Key::Char('d'),
            Key::Char('t'),
            Key::Char('m'),
        ] {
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
            entries.push(file(Group::Tracks, &format!("t{i}")));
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
    fn the_cursor_keeps_two_context_rows_in_the_files_pane() {
        let labels: Vec<String> = (0..20).map(|i| format!("f{i:02}")).collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut pane = focused_pane(specs(&refs));
        drawn(&mut pane, 40, 8);

        for _ in 0..5 {
            pane.on(&key(Key::Down));
        }
        let (_, rows) = drawn(&mut pane, 40, 8);
        let screen = rows.join("\n");
        assert!(screen.contains("f05"), "the selected file: {rows:#?}");
        assert!(screen.contains("f03"), "two rows above: {rows:#?}");
        assert!(screen.contains("f06"), "the next file: {rows:#?}");

        for _ in 0..14 {
            pane.on(&key(Key::Down));
        }
        let (_, rows) = drawn(&mut pane, 40, 8);
        assert!(rows.join("\n").contains("f19"), "the last file: {rows:#?}");
        pane.on(&key(Key::Up));
        let (_, rows) = drawn(&mut pane, 40, 8);
        let screen = rows.join("\n");
        assert!(screen.contains("f18"));
        assert!(screen.contains("f17"), "the previous file stays visible");
    }

    #[test]
    fn the_next_file_stays_visible_across_a_group_header() {
        let mut entries = Vec::new();
        for i in 0..10 {
            entries.push(file(Group::Tracks, &format!("t{i:02}")));
        }
        for i in 0..10 {
            entries.push(file(Group::Specs, &format!("s{i:02}")));
        }
        let mut pane = focused_pane(entries);
        drawn(&mut pane, 40, 8);
        for _ in 0..9 {
            pane.on(&key(Key::Down));
        }
        let (_, rows) = drawn(&mut pane, 40, 8);
        let screen = rows.join("\n");
        assert!(screen.contains("t09"), "{rows:#?}");
        assert!(screen.contains("── specs"), "{rows:#?}");
        assert!(screen.contains("s00"), "the next file crosses the header");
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
        // An empty project: row zero, nothing to preview.
        assert_eq!(pane.set_browser(&Browser::with_entries(Vec::new())), None);
        assert_eq!(pane.sel, 0);
    }

    #[test]
    fn group_jumps_land_on_the_first_file_of_the_group() {
        let mut pane = focused_pane(vec![
            file(Group::Tracks, "alpha"),
            file(Group::Tasks, "k7f3"),
            file(Group::Specs, "ctx"),
            file(Group::Specs, "overview"),
        ]);
        assert_eq!(pane.jump_to(Group::Specs), preview("ctx"));
        pane.sel = 1;
        assert_eq!(pane.jump_group(1), preview("k7f3"));
        assert_eq!(pane.sel, 3);
        assert_eq!(pane.jump_group(-1), preview("alpha"));
        assert_eq!(pane.sel, 1);
        // Beyond the last group: stays.
        pane.sel = 6;
        assert_eq!(pane.jump_group(1), None);
        assert_eq!(pane.sel, 6);
        // A group without files: a notice.
        let mut empty = focused_pane(specs(&["ctx"]));
        assert_eq!(
            empty.jump_to(Group::Tasks),
            Some(Msg::Notice("no tasks files".into()))
        );
        // From a header row, the group is the header's.
        pane.sel = 0;
        assert_eq!(pane.jump_group(1), preview("k7f3"));
        // `r`/`s` from the keys.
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
    fn tasks_without_slugs_show_the_id_once_in_muted() {
        let mut pane = FilesPane::new(Theme::resolve(&Palette::default()).unwrap());
        pane.set_browser(&Browser::with_entries(vec![
            file(Group::Tracks, "alpha"),
            task("k7f3", "ready"),
        ]));
        let (buffer, rows) = drawn(&mut pane, 80, 12);
        assert!(rows.join("\n").contains("── tasks"));
        let task = rows.iter().position(|r| r.contains("k7f3")).unwrap();
        assert!(rows[task].contains("● k7f3"), "{rows:#?}");
        assert_eq!(rows[task].matches("k7f3").count(), 1);
        let x = column(&rows[task], "k7f3");
        assert_eq!(buffer[(x, task as u16)].fg, pane.theme.muted.fg.unwrap());
    }

    #[test]
    fn task_rows_mute_the_id_but_not_the_slug() {
        let mut pane = FilesPane::new(Theme::resolve(&Palette::default()).unwrap());
        pane.set_browser(&Browser::with_entries(vec![task_with_slug(
            "k7f3",
            "store-export-import",
            "ready",
        )]));
        let (buffer, rows) = drawn(&mut pane, 60, 12);
        let row = rows.iter().position(|r| r.contains("k7f3")).unwrap();
        assert!(
            rows[row].contains("● k7f3 store-export-import"),
            "{rows:#?}"
        );
        let id = column(&rows[row], "k7f3");
        let slug = column(&rows[row], "store-export-import");
        assert_eq!(buffer[(id, row as u16)].fg, pane.theme.muted.fg.unwrap());
        assert_ne!(buffer[(slug, row as u16)].fg, pane.theme.muted.fg.unwrap());
    }

    #[test]
    fn narrow_task_rows_keep_the_id_and_ellipsize_the_slug() {
        let mut pane = focused_pane(vec![task_with_slug(
            "k7f3",
            "store-export-import",
            "ready",
        )]);
        let (_, rows) = drawn(&mut pane, 18, 6);
        let row = rows.iter().position(|r| r.contains("k7f3")).unwrap();
        assert!(rows[row].contains("● k7f3 store-…"), "{rows:#?}");
        assert!(!rows[row].contains("store-export-import"), "{rows:#?}");
    }

    #[test]
    fn rows_show_the_colored_dot_and_stage_of_stored_tasks() {
        // header, k7f3 (selected), k7f4
        let mut pane = focused_pane(vec![
            task_with_slug("k7f3", "show-stored-tasks", "in-progress/implement"),
            task_with_slug("k7f4", "ready-work", "ready"),
        ]);
        let (buffer, rows) = drawn(&mut pane, 60, 12);
        let row = rows.iter().position(|r| r.contains("k7f4")).unwrap();
        assert!(rows[row].contains("  ● k7f4 ready-work"), "{rows:#?}");
        let x = column(&rows[row], "●");
        assert_eq!(
            buffer[(x, row as u16)].fg,
            pane.theme.task_ready.fg.unwrap()
        );
        let selected = rows
            .iter()
            .position(|r| r.contains("▶ ● k7f3 show-stored-tasks i"))
            .unwrap();
        let dot = column(&rows[selected], "●");
        assert_eq!(
            buffer[(dot, selected as u16)].fg,
            pane.theme.task_in_progress.fg.unwrap()
        );
        assert_eq!(
            buffer[(dot, selected as u16)].bg,
            pane.theme.selection_bar.bg.unwrap()
        );
        let stage = rows[selected][..rows[selected].rfind('i').unwrap()]
            .chars()
            .count() as u16;
        assert!(
            buffer[(stage, selected as u16)]
                .modifier
                .contains(Modifier::DIM)
        );
    }

    #[test]
    fn every_status_has_its_dot_color_and_terminal_dots_are_dim() {
        let entries = vec![
            task_with_slug("a111", "draft", "draft"),
            task_with_slug("b222", "ready", "ready"),
            task_with_slug("c333", "working", "in-progress/review"),
            task_with_slug("d444", "approval", "approval"),
            task_with_slug("e555", "blocked", "blocked"),
            task_with_slug("f666", "done", "done"),
            task_with_slug("g777", "dropped", "dropped"),
        ];
        let mut pane = focused_pane(entries);
        let (buffer, rows) = drawn(&mut pane, 80, 16);
        let cases = [
            ("draft", pane.theme.task_draft.fg.unwrap(), false),
            ("ready", pane.theme.task_ready.fg.unwrap(), false),
            ("working", pane.theme.task_in_progress.fg.unwrap(), false),
            ("approval", pane.theme.task_approval.fg.unwrap(), false),
            ("blocked", pane.theme.task_blocked.fg.unwrap(), false),
            ("done", pane.theme.task_done.fg.unwrap(), true),
            ("dropped", pane.theme.task_dropped.fg.unwrap(), true),
        ];
        for (name, color, dim) in cases {
            let row = rows
                .iter()
                .position(|row| row.contains(name) && row.contains('●'))
                .unwrap();
            let x = column(&rows[row], "●");
            assert_eq!(buffer[(x, row as u16)].fg, color, "{name}");
            assert_eq!(
                buffer[(x, row as u16)].modifier.contains(Modifier::DIM),
                dim,
                "{name}"
            );
        }
        let heading = rows
            .iter()
            .position(|row| row.contains("done") && !row.contains('●'))
            .unwrap();
        let x = column(&rows[heading], "done");
        assert_eq!(buffer[(x, heading as u16)].fg, pane.theme.muted.fg.unwrap());
        assert!(buffer[(x, heading as u16)].modifier.contains(Modifier::DIM));
    }

    #[test]
    fn stage_letters_are_compact() {
        for (stage, letter) in [
            (Stage::Implement, 'i'),
            (Stage::Verify, 'v'),
            (Stage::Review, 'r'),
            (Stage::Fix, 'f'),
        ] {
            assert_eq!(
                stage_letter(Some(&format!("in-progress/{stage}"))),
                Some(letter)
            );
        }
        assert_eq!(stage_letter(Some("ready")), None);
        assert_eq!(stage_letter(Some("approval/review")), None);
    }

    #[test]
    fn nested_spec_labels_fit_the_pane_and_preview_their_full_path() {
        let pane = focused_pane(specs(&["research/latency"]));
        assert_eq!(pane.width(200), 5 + "research/latency".len() as u16);
        assert_eq!(pane.preview(), preview("research/latency"));
    }

    #[test]
    fn width_fits_the_longest_row_up_to_a_quarter() {
        // The text of the row, plus pointer (2) + borders (2) + a column of air.
        let long = "a-very-long-file-name-here";
        let pane = focused_pane(specs(&[long, "ctx"]));
        assert_eq!(pane.width(200), 5 + long.len() as u16);
        assert_eq!(pane.width(80), 20, "a quarter of the screen");
        assert_eq!(pane.width(40), 18, "but never below 18");
        // A stored row adds "● ", the id and separator, and an optional stage.
        let slug = "show-stored-tasks";
        let pane = focused_pane(vec![task_with_slug(
            "k7f3",
            slug,
            "in-progress/implement",
        )]);
        assert_eq!(pane.width(400), 5 + slug.len() as u16 + 9);
        let pane = focused_pane(vec![task_with_slug("k7f3", slug, "ready")]);
        assert_eq!(pane.width(400), 5 + slug.len() as u16 + 7);
        // Nothing to show: the minimum.
        assert_eq!(FilesPane::new(pane.theme.clone()).width(200), 18);
    }
}

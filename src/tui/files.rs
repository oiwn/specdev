//! The files pane: the grouped list of spec files. Owner: coder (task 0048).
//!
//! The pane owns its rows, its cursor, which folds are open, and the row
//! count of its last draw (what PageUp/PageDown move by). The model pushes
//! the browser to it with `set_browser` and applies the `Msg`s its keys
//! return; a cursor that lands on another file asks for a preview, one on
//! a fold row leaves the view as it is.

use std::collections::HashSet;

use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, Key, KeyModifiers, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::layout::Rect;
use tuirealm::ratatui::style::Style;
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{List, ListItem, ListState};
use tuirealm::state::{State, StateValue};

use specdev_api::task::{Stage, Status};

use super::app::{Msg, pane_block, quit_now};
use super::browser::{Browser, Entry, FlatItem, Group, Heading};
use super::theme::Theme;

const SCROLL_MARGIN: usize = 2;
/// Columns of indent per folder.
const INDENT: usize = 2;
/// What a row says of a draft the operator approved; the dot alone is color.
/// Nine columns, so it still fits the pane on an 80-column screen.
const APPROVED: &str = " approved";

pub struct FilesPane {
    props: Props,
    theme: Theme,
    /// Every row in display order, folders open or not.
    all: Vec<FlatItem>,
    /// The rows on screen: `all` without what the folded rows hide.
    items: Vec<FlatItem>,
    /// The fold rows the operator opened, by key; every other fold is folded.
    opened: HashSet<String>,
    /// The cursor: a row of `items`.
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
            all: Vec::new(),
            items: Vec::new(),
            opened: HashSet::new(),
            sel: 0,
            rows: 0,
        }
    }

    /// Swap the palette without remounting: the cursor, folds, and page size
    /// stay as they are.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Focused, or still drawn as the active pane under a popup: the model
    /// sets `AlwaysActive` on the pane a popup opened over.
    fn active(&self) -> bool {
        [Attribute::Focus, Attribute::AlwaysActive]
            .into_iter()
            .any(|attr| matches!(self.props.get(attr), Some(AttrValue::Flag(true))))
    }

    /// The rows to show, from the browser (at start and after a directory
    /// changed). Folds keep their state: one seen for the first time is
    /// folded, one the operator opened stays open. The cursor stays on its
    /// row, or on its file: folds hiding that file open. A file that is gone
    /// leaves the cursor on the nearest row of its group or an earlier one,
    /// which asks for a preview. At the start the cursor is on the first
    /// file, whatever folds hide it open.
    pub fn set_browser(&mut self, browser: &Browser) -> Option<Msg> {
        let before = self.items.get(self.sel).cloned();
        self.all = browser.flat();
        // A fold the list lost starts over when it returns.
        let all = &self.all;
        self.opened.retain(|key| {
            all.iter()
                .any(|row| row.fold().is_some_and(|fold| &fold.key == key))
        });
        self.recompute();
        let found = |rows: &[FlatItem]| {
            before
                .as_ref()
                .and_then(|row| rows.iter().position(|other| other.same_as(row)))
        };
        if let Some(i) = found(&self.items) {
            self.sel = i;
            return None;
        }
        if let Some(at) = found(&self.all) {
            self.open_down_to(at);
            self.sel = found(&self.items).unwrap_or(self.sel);
            return None;
        }
        let Some(before) = before else {
            // The start, or a list that was empty: the first file.
            return match self.all.iter().position(FlatItem::is_file) {
                Some(at) => {
                    self.open_down_to(at);
                    self.sel =
                        self.items.iter().position(FlatItem::is_file).unwrap_or(0);
                    self.preview()
                }
                None => {
                    self.sel = 0;
                    None
                }
            };
        };
        // Gone: the nearest row of its group or an earlier one, else the first row.
        let task_neighbor = before.entry.as_ref().and_then(|entry| {
            entry.task_id.as_ref()?;
            (0..self.items.len())
                .filter(|&i| self.items[i].selectable())
                .min_by_key(|&i| i.abs_diff(self.sel))
        });
        let near = task_neighbor
            .or_else(|| {
                self.items
                    .iter()
                    .rposition(|row| row.selectable() && row.group <= before.group)
            })
            .or_else(|| self.items.iter().position(FlatItem::selectable));
        match near {
            Some(i) => {
                self.sel = i;
                self.preview()
            }
            None => {
                self.sel = 0;
                None
            }
        }
    }

    /// The rows on screen: whatever sits under a folded row goes with it.
    fn recompute(&mut self) {
        // The folds that are open, and on screen themselves.
        let mut open: HashSet<&str> = HashSet::new();
        self.items = self
            .all
            .iter()
            .filter(|row| {
                let shown = row
                    .inside
                    .as_ref()
                    .is_none_or(|inside| open.contains(inside.as_str()));
                if shown
                    && let Some(fold) = row.fold()
                    && self.opened.contains(&fold.key)
                {
                    open.insert(fold.key.as_str());
                }
                shown
            })
            .cloned()
            .collect();
    }

    /// Open every fold on the way down to the row at `at` of `all`, so that
    /// the row is on screen.
    fn open_down_to(&mut self, at: usize) {
        let mut inside = self.all[at].inside.clone();
        while let Some(key) = inside {
            self.opened.insert(key.clone());
            inside = self.fold_row(&key).and_then(|row| row.inside.clone());
        }
        self.recompute();
    }

    /// The fold row with this key, in `all`.
    fn fold_row(&self, key: &str) -> Option<&FlatItem> {
        self.all
            .iter()
            .find(|row| row.fold().is_some_and(|fold| fold.key == key))
    }

    /// `r`/`s`: cursor to the first row of the group, a file or a fold row,
    /// or a notice when the project has none.
    pub fn jump_to(&mut self, group: Group) -> Option<Msg> {
        match self
            .items
            .iter()
            .position(|i| i.group == group && i.selectable())
        {
            Some(i) => {
                self.sel = i;
                self.preview()
            }
            None => Some(Msg::Notice(format!("no {} files", group.title()))),
        }
    }

    /// `[`/`]`: first row of the previous/next group in display order
    /// (tracks, tasks, specs). Groups are contiguous in `flat()`: the
    /// first row the cursor may stop on is its start.
    pub fn jump_group(&mut self, delta: i32) -> Option<Msg> {
        let current = self
            .items
            .get(self.sel)
            .map(|i| i.group)
            .or_else(|| self.items.first().map(|i| i.group))?;
        let mut starts: Vec<(Group, usize)> = Vec::new();
        for (i, item) in self.items.iter().enumerate() {
            if item.selectable()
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

    /// Wide enough for the longest row there is, folded or not, so that a
    /// fold opening never moves the document; never more than a quarter of
    /// the screen: the document is what's being read.
    pub fn width(&self, total: u16) -> u16 {
        let longest = self
            .all
            .iter()
            .filter_map(|row| {
                let indent = INDENT * row.depth;
                if let Some(entry) = &row.entry {
                    let stage =
                        stage_letter(entry.status.as_deref()).map_or(0, |_| 2);
                    // Stored rows add a dot and space, the id, an optional
                    // stage, and the approval mark of a draft.
                    let dot = entry.status.as_ref().map_or(0, |_| 2);
                    let id = entry.task_id.as_deref().map_or(0, |id| {
                        id.chars().count() + usize::from(!entry.label.is_empty())
                    });
                    let approved = approved_width(entry);
                    return Some(
                        indent
                            + entry.label.chars().count()
                            + id
                            + dot
                            + stage
                            + approved,
                    );
                }
                // A fold row at its widest: the arrow and a space, the name,
                // two spaces, the count.
                let fold = row.fold()?;
                Some(
                    indent
                        + format!("▸ {}  {}", fold.name, fold.count)
                            .chars()
                            .count(),
                )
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

    /// The file under the cursor is always the one shown; on a fold row
    /// the view keeps what it has.
    fn preview(&self) -> Option<Msg> {
        self.items
            .get(self.sel)
            .and_then(|i| i.entry.as_ref())
            .map(|e| Msg::Preview(e.path.clone()))
    }

    pub(super) fn selected_task_id(&self) -> Option<&str> {
        self.items.get(self.sel)?.entry.as_ref()?.task_id.as_deref()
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
            if self.items[i as usize].selectable() {
                self.sel = i as usize;
                return self.preview();
            }
        }
    }

    /// PageUp/PageDown: one page of rows, using the row count of the last
    /// draw. Before any draw it is a single step.
    fn page(&mut self, delta: i32) -> Option<Msg> {
        let len = self.items.len() as i32;
        if len == 0 || self.rows == 0 {
            return self.move_selection(delta);
        }
        let target =
            (self.sel as i32 + delta * self.rows as i32).clamp(0, len - 1) as usize;
        // Land on a row the cursor may stop on: onward past headings, else
        // back toward the cursor.
        let found = if delta > 0 {
            (target..self.items.len())
                .find(|i| self.items[*i].selectable())
                .or_else(|| {
                    (self.sel..target)
                        .rev()
                        .find(|i| self.items[*i].selectable())
                })
        } else {
            (0..=target)
                .rev()
                .find(|i| self.items[*i].selectable())
                .or_else(|| {
                    (target..self.sel).find(|i| self.items[*i].selectable())
                })
        };
        match found {
            Some(i) if i != self.sel => {
                self.sel = i;
                self.preview()
            }
            _ => None,
        }
    }

    /// Whether the cursor is on a fold row.
    fn on_fold(&self) -> bool {
        self.items
            .get(self.sel)
            .is_some_and(|row| row.fold().is_some())
    }

    /// Enter, `→`, `l` or Space on a fold row: open or close it. The cursor
    /// stays on the row and the view keeps its file.
    fn toggle(&mut self) -> Option<Msg> {
        let key = self
            .items
            .get(self.sel)
            .and_then(|row| row.fold())
            .map(|fold| fold.key.clone())?;
        if !self.opened.remove(&key) {
            self.opened.insert(key);
        }
        self.recompute();
        None
    }

    /// `←`/`h`: an open fold row closes; a file inside a folder goes up to
    /// the folder's row. A folded row, or a file at the top, stays.
    fn leave(&mut self) -> Option<Msg> {
        let row = self.items.get(self.sel)?;
        if let Some(fold) = row.fold() {
            if self.opened.remove(&fold.key) {
                self.recompute();
            }
        } else if let Some(key) = &row.inside
            && let Some(i) = self
                .items
                .iter()
                .position(|row| row.fold().is_some_and(|fold| &fold.key == key))
        {
            self.sel = i;
        }
        None
    }
}

impl Component for FilesPane {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let theme = &self.theme;
        let active = self.active();
        let block = pane_block(" files ", active, theme);
        let row_width = block.inner(area).width as usize;
        let mut rows: Vec<ListItem> = Vec::new();
        // Rows the cursor may sit on, and the one it is on, as display rows:
        // spacer rows shift these away from `items` indices.
        let mut cursor_rows = Vec::new();
        let mut selected_row = None;
        let mut last_group: Option<Group> = None;
        for (i, item) in self.items.iter().enumerate() {
            let selected = i == self.sel;
            let indent = " ".repeat(INDENT * item.depth);
            match item.heading.as_ref() {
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
                Some(Heading::Folder(fold) | Heading::Done(fold)) => {
                    // `done` keeps the muted look of the heading it was.
                    let rest = if matches!(item.heading, Some(Heading::Done(_))) {
                        theme.muted.dim()
                    } else {
                        Style::new()
                    };
                    let look = Look::new(theme, selected, active, rest);
                    cursor_rows.push(rows.len());
                    if selected {
                        selected_row = Some(rows.len());
                    }
                    let folded = !self.opened.contains(&fold.key);
                    let arrow = if folded { "▸" } else { "▾" };
                    let mut line = vec![
                        Span::styled(look.pointer, look.pointer_style),
                        Span::styled(indent, look.style),
                        Span::styled(format!("{arrow} {}", fold.name), look.style),
                    ];
                    if folded {
                        let count = format!("  {}", fold.count);
                        line.push(Span::styled(
                            count,
                            look.accent(theme, theme.muted.dim()),
                        ));
                    }
                    rows.push(ListItem::new(Line::from(line)));
                }
                None => {
                    let Some(entry) = &item.entry else {
                        continue;
                    };
                    let rest = if entry.read_only {
                        theme.muted
                    } else {
                        Style::new()
                    };
                    let look = Look::new(theme, selected, active, rest);
                    cursor_rows.push(rows.len());
                    if selected {
                        selected_row = Some(rows.len());
                    }
                    let style = look.style;
                    let mut line = vec![
                        Span::styled(look.pointer, look.pointer_style),
                        Span::styled(indent, style),
                    ];
                    if entry.status.is_some() {
                        line.push(Span::styled(
                            "●",
                            look.accent(
                                theme,
                                status_style(theme, entry.status.as_deref()),
                            ),
                        ));
                        line.push(Span::styled(" ", style));
                    }
                    if let Some(id) = &entry.task_id {
                        line.push(Span::styled(
                            id.clone(),
                            look.accent(theme, theme.muted),
                        ));
                        if !entry.label.is_empty() {
                            let stage = stage_letter(entry.status.as_deref());
                            // The mark stays on the row: the slug gives way.
                            let fixed = look.pointer.chars().count()
                                + INDENT * item.depth
                                + 2
                                + id.chars().count()
                                + 1
                                + stage.map_or(0, |_| 2)
                                + approved_width(entry);
                            let label = ellipsize(
                                &entry.label,
                                row_width.saturating_sub(fixed),
                            );
                            if !label.is_empty() {
                                line.push(Span::styled(" ", style));
                                line.push(Span::styled(label, style));
                            }
                        }
                    } else {
                        line.push(Span::styled(entry.label.clone(), style));
                    }
                    if entry.approved_draft {
                        line.push(Span::styled(
                            APPROVED,
                            look.accent(theme, theme.checkbox_done),
                        ));
                    }
                    if let Some(letter) = stage_letter(entry.status.as_deref()) {
                        line.push(Span::styled(" ", style));
                        line.push(Span::styled(
                            letter.to_string(),
                            look.accent(theme, theme.muted.dim()),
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
            if let Some(at) = cursor_rows.iter().position(|&row| row == selected) {
                if let Some(&previous) =
                    at.checked_sub(1).and_then(|i| cursor_rows.get(i))
                {
                    above = above.min(previous);
                }
                if let Some(&next) = cursor_rows.get(at + 1) {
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
            Key::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Msg::ShowPalette)
            }
            Key::Char('t') => Some(Msg::JumpTo(Group::Tasks)),
            Key::Char('r') => Some(Msg::JumpTo(Group::Tracks)),
            Key::Char('s') => Some(Msg::JumpTo(Group::Specs)),
            Key::Char('[') => Some(Msg::JumpGroup(-1)),
            Key::Char(']') => Some(Msg::JumpGroup(1)),
            Key::Up | Key::Char('k') => self.move_selection(-1),
            Key::Down | Key::Char('j') => self.move_selection(1),
            Key::PageUp => self.page(-1),
            Key::PageDown => self.page(1),
            Key::Char(' ') => self.toggle(),
            Key::Right | Key::Char('l') | Key::Enter if self.on_fold() => {
                self.toggle()
            }
            // The model focuses the view only when a file is open.
            Key::Right | Key::Char('l') | Key::Enter | Key::Char('g') => {
                Some(Msg::FocusView)
            }
            Key::Char('c') => Some(Msg::ComposeCursor),
            Key::Char('e') => Some(Msg::EditCursor),
            Key::Char('a') => Some(Msg::ApproveTask),
            Key::Char('d') if self.selected_task_id().is_some() => {
                Some(Msg::DeleteTask)
            }
            // `>` and `<` act on list items in the view.
            Key::Char('>') | Key::Char('<') => None,
            Key::Left | Key::Char('h') => self.leave(),
            _ => None,
        }
    }
}

/// How a row the cursor may sit on is drawn.
struct Look {
    pointer: &'static str,
    pointer_style: Style,
    /// The row's text: the selection bar when the cursor is on it and the
    /// pane has the focus, else the row's own style.
    style: Style,
    bar: bool,
}

impl Look {
    fn new(theme: &Theme, selected: bool, active: bool, rest: Style) -> Self {
        let style = if selected && active {
            theme.selection_bar
        } else {
            rest
        };
        Self {
            pointer: if selected { "▶ " } else { "  " },
            pointer_style: if selected && !active {
                theme.selection
            } else {
                style
            },
            style,
            bar: selected && active,
        }
    }

    /// A secondary span (id, dot, stage, count): its own style off the bar;
    /// on the bar, the bar's colors without bold or dim, so it stays
    /// readable (muted or same-hue colors vanish on the selection color).
    fn accent(&self, theme: &Theme, span: Style) -> Style {
        if self.bar {
            let bar = theme.selection_bar;
            let mut style = Style::new();
            if let Some(fg) = bar.fg {
                style = style.fg(fg);
            }
            if let Some(bg) = bar.bg {
                style = style.bg(bg);
            }
            style
        } else {
            span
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

/// Columns the approval mark of this row takes; none without one.
fn approved_width(entry: &Entry) -> usize {
    usize::from(entry.approved_draft) * APPROVED.chars().count()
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
    use std::path::PathBuf;
    use tuirealm::event::KeyEvent;
    use tuirealm::ratatui::Terminal;
    use tuirealm::ratatui::backend::TestBackend;
    use tuirealm::ratatui::buffer::Buffer;
    use tuirealm::ratatui::style::Modifier;

    /// A file of a group. A label with a `/` is a nested spec
    /// (`research/latency`): its folders, then its own name.
    fn file(group: Group, label: &str) -> Entry {
        let (folders, name) = label.rsplit_once('/').unwrap_or(("", label));
        Entry {
            path: PathBuf::from(format!("specs/{label}.md")),
            label: name.to_string(),
            task_id: None,
            group,
            folders: folders
                .split('/')
                .filter(|part| !part.is_empty())
                .map(str::to_string)
                .collect(),
            status: None,
            approved_draft: false,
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
            folders: Vec::new(),
            status: Some(status.to_string()),
            approved_draft: false,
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

    /// The pane on these entries with every fold open: the whole list is on
    /// screen, the cursor where `focused_pane` left it.
    fn unfolded(entries: Vec<Entry>) -> FilesPane {
        let mut pane = focused_pane(entries);
        let folds: Vec<String> = pane
            .all
            .iter()
            .filter_map(|row| row.fold())
            .map(|fold| fold.key.clone())
            .collect();
        pane.opened.extend(folds);
        pane.recompute();
        pane
    }

    /// The pane's rows on a 40 × 12 screen, trailing blanks trimmed.
    fn text(pane: &mut FilesPane) -> Vec<String> {
        drawn(pane, 40, 12)
            .1
            .iter()
            .map(|row| row.trim().to_string())
            .collect()
    }

    /// Whether the pane shows `needle`.
    fn shows(pane: &mut FilesPane, needle: &str) -> bool {
        text(pane).join("\n").contains(needle)
    }

    #[test]
    fn keys_become_messages() {
        let mut pane = focused_pane(specs(&["ctx"]));
        let cases = vec![
            (Key::Char('q'), Some(Msg::Quit)),
            (Key::Esc, Some(Msg::EscFiles)),
            (Key::Tab, Some(Msg::SwitchPane)),
            (Key::Char('?'), Some(Msg::ShowHelp)),
            (Key::Char('t'), Some(Msg::JumpTo(Group::Tasks))),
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
            (Key::Char('a'), Some(Msg::ApproveTask)),
        ];
        for (code, expected) in cases {
            assert_eq!(pane.on(&key(code)), expected, "{code:?}");
        }
        // Nothing to act on for this spec row; the uppercase key is a letter.
        for code in [
            Key::Char('>'),
            Key::Char('<'),
            Key::Left,
            Key::Char('h'),
            Key::Char('d'),
            Key::Char('m'),
            Key::Char('A'),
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
        // On the bar, secondary spans take the bar's text color: a dot in
        // the selection's own hue would vanish, muted gray is unreadable.
        let dot = column(&rows[selected], "●");
        assert_eq!(
            buffer[(dot, selected as u16)].fg,
            pane.theme.selection_bar.fg.unwrap()
        );
        assert_eq!(
            buffer[(dot, selected as u16)].bg,
            pane.theme.selection_bar.bg.unwrap()
        );
        let stage = rows[selected][..rows[selected].rfind('i').unwrap()]
            .chars()
            .count() as u16;
        let cell = &buffer[(stage, selected as u16)];
        assert_eq!(cell.fg, pane.theme.selection_bar.fg.unwrap());
        assert!(!cell.modifier.contains(Modifier::DIM));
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
        let mut pane = unfolded(entries);
        // Unfocused: no bar, so the cursor row shows its own dot color too.
        pane.attr(Attribute::Focus, AttrValue::Flag(false));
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
        // The done row keeps the muted look of the heading it was.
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
    fn approved_drafts_say_so_in_their_row() {
        let mut approved = task_with_slug("a101", "add-search-filters", "draft");
        approved.approved_draft = true;
        // Unfocused, so every row shows its own colors.
        let mut pane = focused_pane(vec![
            approved,
            task_with_slug("a102", "fresh-draft", "draft"),
        ]);
        pane.attr(Attribute::Focus, AttrValue::Flag(false));
        let (buffer, rows) = drawn(&mut pane, 60, 12);
        let screen = rows.join("\n");
        assert!(
            screen.contains("● a101 add-search-filters approved"),
            "{screen}"
        );
        assert!(screen.contains("● a102 fresh-draft"), "{screen}");
        assert_eq!(screen.matches(" approved").count(), 1, "{screen}");
        let row = rows.iter().position(|r| r.contains("a101")).unwrap();
        let x = column(&rows[row], "approved");
        assert_eq!(
            buffer[(x, row as u16)].fg,
            pane.theme.checkbox_done.fg.unwrap()
        );
        // The pane grows for it: pointer, borders, a column of air, the dot,
        // the id, and the word.
        assert_eq!(
            pane.width(200),
            5 + 2
                + "a101".len() as u16
                + 1
                + "add-search-filters".len() as u16
                + APPROVED.len() as u16
        );

        // Focused: on the bar, the word takes the bar's text color.
        pane.attr(Attribute::Focus, AttrValue::Flag(true));
        let (buffer, rows) = drawn(&mut pane, 60, 12);
        let row = rows.iter().position(|r| r.contains("a101")).unwrap();
        let x = column(&rows[row], "approved");
        assert_eq!(
            buffer[(x, row as u16)].fg,
            pane.theme.selection_bar.fg.unwrap()
        );

        // A narrow pane keeps the word and shortens the slug instead.
        let (_, rows) = drawn(&mut pane, 36, 12);
        let row = rows.iter().position(|r| r.contains("a101")).unwrap();
        assert!(
            rows[row].contains("● a101 add-search-filt… approved"),
            "{rows:#?}"
        );
        // The pane of an 80-column screen: the slug is gone, the word stays.
        let (_, rows) = drawn(&mut pane, 20, 12);
        let row = rows.iter().position(|r| r.contains("a101")).unwrap();
        assert!(rows[row].contains("● a101 approved"), "{rows:#?}");
    }

    #[test]
    fn a_folder_starts_folded_with_its_file_count() {
        let mut pane = focused_pane(vec![
            file(Group::Specs, "ctx"),
            file(Group::Specs, "research/one"),
            file(Group::Specs, "research/sub/deep"),
            file(Group::Specs, "research/two"),
        ]);
        // header, ctx, the folder row: the cursor starts on the top-level file.
        assert_eq!((pane.sel, pane.preview()), (1, preview("ctx")));
        let (buffer, rows) = drawn(&mut pane, 40, 8);
        let screen = rows.join("\n");
        let row = rows
            .iter()
            .position(|r| r.contains("▸ research  3"))
            .unwrap_or_else(|| panic!("{rows:#?}"));
        for hidden in ["one", "two", "deep", "sub", "▾"] {
            assert!(!screen.contains(hidden), "`{hidden}` shows: {rows:#?}");
        }
        // The count is muted and dim.
        let x = column(&rows[row], "3");
        assert_eq!(buffer[(x, row as u16)].fg, pane.theme.muted.fg.unwrap());
        assert!(buffer[(x, row as u16)].modifier.contains(Modifier::DIM));
    }

    #[test]
    fn enter_space_and_right_open_a_folder_and_close_it_again() {
        let mut pane = focused_pane(vec![
            file(Group::Specs, "ctx"),
            file(Group::Specs, "research/one"),
            file(Group::Specs, "research/two"),
        ]);
        // header, ctx, ▸ research  2
        assert_eq!(pane.sel, 1);
        assert_eq!(pane.on(&key(Key::Char(' '))), None, "space on a file");
        pane.sel = 2;
        for code in [Key::Enter, Key::Char(' '), Key::Right, Key::Char('l')] {
            assert_eq!(pane.on(&key(code)), None, "{code:?} opens: no message");
            assert_eq!(pane.sel, 2, "the cursor stays on the row");
            let screen = text(&mut pane).join("\n");
            assert!(screen.contains("▾ research"), "{code:?}: {screen}");
            assert!(
                screen.contains("one") && screen.contains("two"),
                "{code:?}: {screen}"
            );
            assert_eq!(pane.on(&key(code)), None, "{code:?} closes: no message");
            let screen = text(&mut pane).join("\n");
            assert!(screen.contains("▸ research  2"), "{code:?}: {screen}");
            assert!(!screen.contains("one"), "{code:?}: {screen}");
        }
        // On a file those keys keep their meaning, and `g` still goes to the
        // view from a fold row.
        pane.sel = 1;
        assert_eq!(pane.on(&key(Key::Right)), Some(Msg::FocusView));
        pane.sel = 2;
        assert_eq!(pane.on(&key(Key::Char('g'))), Some(Msg::FocusView));
        assert!(shows(&mut pane, "▸ research  2"), "`g` opened nothing");
    }

    #[test]
    fn left_goes_up_to_the_folder_and_closes_an_open_one() {
        let mut pane = focused_pane(specs(&["research/sub/deep", "research/one"]));
        // The cursor's file opened its folder on load: header, ▾ research,
        // one, ▸ sub  1. The subfolder is new: folded.
        assert_eq!(pane.sel, 2);
        // Down to the subfolder, open it, down to its file.
        assert_eq!(
            pane.on(&key(Key::Down)),
            None,
            "a fold row previews nothing"
        );
        assert_eq!(pane.sel, 3);
        assert_eq!(pane.on(&key(Key::Enter)), None);
        assert_eq!(pane.on(&key(Key::Down)), preview("research/sub/deep"));
        assert_eq!(pane.sel, 4);
        // ← from the nested file: up to its folder's row.
        assert_eq!(pane.on(&key(Key::Left)), None);
        assert_eq!(pane.sel, 3);
        // ← on an open fold row closes it; on a folded one, nothing.
        assert_eq!(pane.on(&key(Key::Char('h'))), None);
        assert_eq!(pane.sel, 3);
        assert!(shows(&mut pane, "▸ sub  1") && !shows(&mut pane, "deep"));
        assert_eq!(pane.on(&key(Key::Left)), None);
        assert!(shows(&mut pane, "▸ sub  1"));
        // A file directly in a folder goes up to that folder.
        assert_eq!(pane.on(&key(Key::Up)), preview("research/one"));
        assert_eq!(pane.on(&key(Key::Left)), None);
        assert_eq!(pane.sel, 1);
        assert_eq!(pane.on(&key(Key::Left)), None);
        assert!(shows(&mut pane, "▸ research  2"));
        assert_eq!(pane.sel, 1);
    }

    #[test]
    fn the_cursor_opens_the_way_down_to_its_file() {
        // The only file is deep inside: on load, the way down to it opens.
        let mut pane = focused_pane(specs(&["research/sub/deep"]));
        assert_eq!(
            (pane.sel, pane.preview()),
            (3, preview("research/sub/deep"))
        );
        // Each level indents two columns, after the border and the pointer.
        let (_, rows) = drawn(&mut pane, 40, 8);
        let left = (1 + 2) as u16;
        assert_eq!(column(&rows[2], "▾"), left, "{rows:#?}");
        assert_eq!(column(&rows[3], "▾"), left + INDENT as u16, "{rows:#?}");
        assert_eq!(
            column(&rows[4], "deep"),
            left + 2 * INDENT as u16,
            "{rows:#?}"
        );
        // The same on a reload that finds the folders folded under the cursor:
        // they open, and the view is not asked to preview the file again.
        pane.opened.clear();
        assert_eq!(
            pane.set_browser(&Browser::with_entries(specs(&["research/sub/deep"]))),
            None
        );
        assert_eq!(pane.sel, 3);
        assert!(shows(&mut pane, "  ▾ sub"));
        // Gone: the cursor falls to the nearest row of the group, a file
        // here, and previews it.
        assert_eq!(
            pane.set_browser(&Browser::with_entries(specs(&[
                "research/sub/other"
            ]))),
            preview("research/sub/other")
        );
        assert_eq!(pane.sel, 3);
        assert_eq!(
            pane.set_browser(&Browser::with_entries(specs(&["ctx"]))),
            preview("ctx")
        );
        assert_eq!(pane.sel, 1);
    }

    #[test]
    fn fold_state_survives_a_reload_and_a_new_folder_starts_folded() {
        let mut pane = focused_pane(specs(&["research/one"]));
        // Opened for the cursor's file; the operator closes it.
        assert_eq!(pane.sel, 2);
        pane.sel = 1;
        assert_eq!(pane.on(&key(Key::Enter)), None);
        assert!(shows(&mut pane, "▸ research  1"));
        // A reload keeps it closed and the cursor on its row; a folder never
        // seen before is folded too.
        assert_eq!(
            pane.set_browser(&Browser::with_entries(specs(&[
                "research/one",
                "research/sub/two",
                "zeta/three"
            ]))),
            None
        );
        assert_eq!(pane.sel, 1);
        let screen = text(&mut pane).join("\n");
        assert!(
            screen.contains("▸ research  2") && screen.contains("▸ zeta  1"),
            "{screen}"
        );
        assert!(
            !screen.contains("one") && !screen.contains("two"),
            "{screen}"
        );
        // Open it: the subfolder stays folded, and another reload keeps both.
        assert_eq!(pane.on(&key(Key::Enter)), None);
        assert_eq!(pane.sel, 1, "the row keeps its place");
        assert_eq!(
            pane.set_browser(&Browser::with_entries(specs(&[
                "research/one",
                "research/sub/two",
                "research/sub/four",
                "zeta/three"
            ]))),
            None
        );
        let screen = text(&mut pane).join("\n");
        assert!(
            screen.contains("▾ research") && screen.contains("one"),
            "{screen}"
        );
        assert!(
            screen.contains("▸ sub  2") && screen.contains("▸ zeta  1"),
            "{screen}"
        );
        assert!(
            !screen.contains("two") && !screen.contains("four"),
            "{screen}"
        );
    }

    #[test]
    fn done_tasks_fold_under_a_done_row() {
        let entries = vec![
            task_with_slug("a1", "working", "in-progress/implement"),
            task_with_slug("d1", "finished", "done"),
            task_with_slug("d2", "shelved", "dropped"),
        ];
        let mut pane = focused_pane(entries.clone());
        // header, a1, ▸ done  2
        assert_eq!(pane.sel, 1);
        let (buffer, rows) = drawn(&mut pane, 40, 8);
        let done = rows
            .iter()
            .position(|r| r.contains("▸ done  2"))
            .unwrap_or_else(|| panic!("{rows:#?}"));
        assert!(!rows.join("\n").contains("finished"), "{rows:#?}");
        // Muted, like the heading it was.
        let x = column(&rows[done], "done");
        assert_eq!(buffer[(x, done as u16)].fg, pane.theme.muted.fg.unwrap());
        // The cursor stops on it without a preview; Enter shows the tasks.
        assert_eq!(pane.on(&key(Key::Down)), None);
        assert_eq!(pane.sel, 2);
        assert_eq!(pane.on(&key(Key::Enter)), None);
        assert!(shows(&mut pane, "▾ done"));
        assert_eq!(
            pane.on(&key(Key::Down)),
            Some(Msg::Preview(PathBuf::from("task:d1")))
        );
        // A task refresh keeps it open, and the cursor on its task.
        assert_eq!(pane.set_browser(&Browser::with_entries(entries)), None);
        assert_eq!(pane.sel, 3);
        assert!(shows(&mut pane, "● d1 finished"));
        // Closed again: the cursor on the row, a refresh keeps it closed.
        assert_eq!(pane.on(&key(Key::Up)), None);
        assert_eq!(pane.on(&key(Key::Char('l'))), None);
        assert_eq!(
            pane.set_browser(&Browser::with_entries(vec![
                task_with_slug("a1", "working", "in-progress/implement"),
                task_with_slug("d1", "finished", "done"),
                task_with_slug("d2", "shelved", "dropped"),
            ])),
            None
        );
        assert_eq!(pane.sel, 2);
        assert!(shows(&mut pane, "▸ done  2"));
        // No finished task left: no row, and the cursor goes back to a1.
        assert_eq!(
            pane.set_browser(&Browser::with_entries(vec![task_with_slug(
                "a1",
                "working",
                "in-progress/implement"
            )])),
            Some(Msg::Preview(PathBuf::from("task:a1")))
        );
        assert_eq!(pane.sel, 1);
    }

    #[test]
    fn paging_and_group_jumps_stop_on_fold_rows() {
        // header, t0..t3, header, ▸ a  1, ▸ b  1, ▸ c  1: a page of four.
        let mut entries: Vec<_> = (0..4)
            .map(|i| file(Group::Tracks, &format!("t{i}")))
            .collect();
        entries.extend(specs(&["a/one", "b/two", "c/three"]));
        let mut pane = focused_pane(entries);
        assert_eq!(pane.sel, 1);
        drawn(&mut pane, 40, 6);
        assert_eq!(pane.rows, 4);
        // ↓ stops on the folder rows, without a preview.
        for _ in 0..3 {
            pane.on(&key(Key::Down));
        }
        assert_eq!(pane.sel, 4, "t3");
        assert_eq!(pane.on(&key(Key::Down)), None);
        assert_eq!(pane.sel, 6, "the specs header is skipped");
        // PageDown lands on a folder row past a header.
        pane.sel = 3;
        assert_eq!(pane.on(&key(Key::PageDown)), None);
        assert_eq!(pane.sel, 7, "▸ b");
        // Group jumps land on the first row of the group: a folder here.
        assert_eq!(pane.jump_to(Group::Specs), None);
        assert_eq!(pane.sel, 6);
        assert_eq!(pane.jump_group(-1), preview("t0"));
        assert_eq!(pane.jump_group(1), None);
        assert_eq!(pane.sel, 6);
        // PageUp onto a folder row: specs first, then tracks.
        let mut entries = specs(&["ctx", "a/one", "b/two", "c/three"]);
        entries.extend((0..4).map(|i| file(Group::Tracks, &format!("t{i}"))));
        let mut pane = focused_pane(entries);
        // header, ctx, ▸ a, ▸ b, ▸ c, header, t0..t3
        assert_eq!(pane.sel, 1);
        drawn(&mut pane, 40, 6);
        for _ in 0..8 {
            pane.on(&key(Key::Down));
        }
        assert_eq!(pane.sel, 9);
        assert_eq!(pane.on(&key(Key::PageUp)), None);
        assert_eq!(pane.sel, 4, "▸ c");
    }

    #[test]
    fn width_counts_fold_rows_and_indentation() {
        // A folder row at its widest: the arrow, the name, and the count.
        let wide = 5 + "▸ a-long-folder-name  1".chars().count() as u16;
        let mut pane =
            focused_pane(specs(&["a-long-folder-name/some-file", "ctx"]));
        assert_eq!(pane.width(200), wide);
        // Opening it shows the shorter stem, indented: the pane keeps its width.
        assert_eq!(pane.sel, 1);
        assert_eq!(pane.on(&key(Key::Down)), None);
        assert_eq!(pane.on(&key(Key::Enter)), None);
        assert!(shows(&mut pane, "  some-file"));
        assert_eq!(pane.width(200), wide);
        // A deep file counts its indent: the longest row wins.
        let pane = focused_pane(specs(&["ab/cd/a-very-long-file-name-here"]));
        assert_eq!(
            pane.width(200),
            5 + 4 + "a-very-long-file-name-here".len() as u16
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

//! The mail screen: every thread of the project on the left, the selected
//! thread's messages on the right. Watch-only: it never marks anything seen
//! and changes no state.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use specdev_api::routes::{ThreadDetail, ThreadStatus, ThreadSummary};
use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, Key, KeyModifiers, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::layout::{Constraint, Layout, Rect};
use tuirealm::ratatui::style::Style;
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{List, ListItem, ListState, Paragraph};
use tuirealm::state::{State, StateValue};

use super::app::{Msg, pane_block, quit_now};
use super::doc::Doc;
use super::stats::age;
use super::theme::Theme;
use super::view::markdown_lines;

const SCROLL_MARGIN: usize = 2;
/// Message text is laid out in at most this many columns, with a two-column
/// margin on each side of the detail pane.
const MESSAGE_WIDTH: u16 = 100;
const MESSAGE_MARGIN: u16 = 2;

/// Which half of the mail screen has the keys: the thread list or the thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Threads,
    Detail,
}

/// One row of the thread list, after folding the closed threads.
#[derive(Debug, Clone)]
enum Row {
    Thread(ThreadSummary),
    Closed { count: usize },
}

/// What the cursor is on, so polling updates keep the same row selected.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RowKey {
    Thread(String),
    Closed,
}

impl Row {
    fn key(&self) -> RowKey {
        match self {
            Self::Thread(thread) => RowKey::Thread(thread.id.clone()),
            Self::Closed { .. } => RowKey::Closed,
        }
    }

    fn is_closed_thread(&self) -> bool {
        matches!(
            self,
            Self::Thread(thread) if thread.status == ThreadStatus::Closed
        )
    }
}

pub struct MailPane {
    props: Props,
    theme: Theme,
    threads: Vec<ThreadSummary>,
    items: Vec<Row>,
    sel: usize,
    closed_open: bool,
    focus: Focus,
    detail: Option<ThreadDetail>,
    /// The thread the model was last asked to load, so a poll that only
    /// refreshes counts does not reload what is already shown.
    requested_id: Option<String>,
    detail_scroll: u16,
    /// Visible rows of each pane, from the last draw; paging uses them.
    rows: u16,
    detail_rows: u16,
    detail_total: u16,
    /// Whether the last mail fetch failed: the pane title and the status bar
    /// say `stale` as the task list does.
    stale: bool,
    /// The plain-words reason of the last failed mail fetch, shown at the
    /// top of the screen while it lasts.
    error: Option<String>,
    /// The clock used for row times and ages; tests pin it.
    now_ms: i64,
    /// The local project's slug, so its `@slug` suffix can be left out of
    /// the row's sender.
    project_slug: String,
}

impl MailPane {
    pub fn new(theme: Theme) -> Self {
        Self {
            props: Props::default(),
            theme,
            threads: Vec::new(),
            items: Vec::new(),
            sel: 0,
            closed_open: false,
            focus: Focus::Threads,
            detail: None,
            requested_id: None,
            detail_scroll: 0,
            rows: 0,
            detail_rows: 0,
            detail_total: 0,
            stale: false,
            error: None,
            now_ms: now_ms(),
            project_slug: String::new(),
        }
    }

    /// Swap the palette without remounting: the cursor, scroll, and open
    /// closed fold stay as they are.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub fn set_stale(&mut self, stale: bool) {
        self.stale = stale;
    }

    pub fn set_error(&mut self, error: Option<String>) {
        self.error = error;
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Pin the clock used for the list rows; tests call this.
    #[cfg(test)]
    pub fn set_now_ms(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
    }

    /// Tell the pane which project it belongs to, so addresses in the local
    /// project drop their `@slug` suffix on screen.
    pub fn set_project_slug(&mut self, slug: impl Into<String>) {
        self.project_slug = slug.into();
    }

    /// The header line above the panes: counts from the last thread list,
    /// and `no mail yet` when it held none.
    fn stats_line(&self, now: i64) -> String {
        if self.threads.is_empty() {
            return "no mail yet".to_string();
        }
        let open = self
            .threads
            .iter()
            .filter(|thread| thread.status == ThreadStatus::Open)
            .count();
        let closed = self.threads.len() - open;
        let messages: usize = self.threads.iter().map(|thread| thread.count).sum();
        let last = self
            .threads
            .iter()
            .map(|thread| thread.updated)
            .max()
            .unwrap_or(0);
        let count = |n: usize, word: &str| {
            format!("{n} {word}{}", if n == 1 { "" } else { "s" })
        };
        format!(
            "{} · {open} open · {closed} closed · {} · last {}",
            count(self.threads.len(), "thread"),
            count(messages, "message"),
            age(now, last),
        )
    }

    /// The status-bar hint for the focused half of the mail screen.
    pub fn hint(&self) -> &'static str {
        match self.focus {
            Focus::Threads => {
                "↑↓ thread · PgUp/PgDn page · → read thread · q quit · ? help"
            }
            Focus::Detail => {
                "↑↓ scroll · PgUp/PgDn page · ← threads · q quit · ? help"
            }
        }
    }

    /// Focused, or still drawn as the active pane under a popup.
    fn active(&self) -> bool {
        [Attribute::Focus, Attribute::AlwaysActive]
            .into_iter()
            .any(|attr| matches!(self.props.get(attr), Some(AttrValue::Flag(true))))
    }

    /// Replace the thread list. Newest activity first; closed threads sit
    /// under the folded `closed` row. The cursor keeps its thread if it is
    /// still visible; returns a message when the selected thread changed and
    /// its detail must be loaded.
    pub fn set_threads(&mut self, mut threads: Vec<ThreadSummary>) -> Option<Msg> {
        threads.sort_by(|left, right| {
            right
                .updated
                .cmp(&left.updated)
                .then_with(|| left.id.cmp(&right.id))
        });
        let keep = self.items.get(self.sel).map(Row::key);
        self.threads = threads;
        self.rebuild(keep.as_ref());
        self.selection_msg()
    }

    fn rebuild(&mut self, keep: Option<&RowKey>) {
        let mut items = Vec::new();
        for thread in &self.threads {
            if thread.status == ThreadStatus::Open {
                items.push(Row::Thread(thread.clone()));
            }
        }
        let closed: Vec<_> = self
            .threads
            .iter()
            .filter(|thread| thread.status == ThreadStatus::Closed)
            .cloned()
            .collect();
        if !closed.is_empty() {
            items.push(Row::Closed {
                count: closed.len(),
            });
            if self.closed_open {
                items.extend(closed.into_iter().map(Row::Thread));
            }
        }
        self.items = items;
        if let Some(key) = keep
            && let Some(i) = self.items.iter().position(|row| row.key() == *key)
        {
            self.sel = i;
        } else if self.items.is_empty() {
            self.sel = 0;
        } else {
            self.sel = self.sel.min(self.items.len() - 1);
        }
        if self.items.is_empty() {
            self.detail = None;
            self.requested_id = None;
            self.detail_scroll = 0;
        }
    }

    pub(super) fn cursor_thread_id(&self) -> Option<&str> {
        match self.items.get(self.sel)? {
            Row::Thread(thread) => Some(thread.id.as_str()),
            Row::Closed { .. } => None,
        }
    }

    /// Tell the model to load the thread under the cursor when it changed;
    /// moving onto the closed fold keeps the thread already shown.
    fn selection_msg(&mut self) -> Option<Msg> {
        let id = self.cursor_thread_id().map(str::to_string)?;
        if self.requested_id.as_deref() == Some(id.as_str()) {
            return None;
        }
        self.requested_id = Some(id.clone());
        if self
            .detail
            .as_ref()
            .is_some_and(|detail| detail.thread.id != id)
        {
            self.detail = None;
            self.detail_scroll = 0;
        }
        Some(Msg::MailSelect)
    }

    /// Accept a fetched thread when it is still the selected one; returns
    /// whether it was shown.
    pub fn receive_detail(&mut self, id: &str, detail: ThreadDetail) -> bool {
        if self.requested_id.as_deref() != Some(id) {
            return false;
        }
        let different = self
            .detail
            .as_ref()
            .is_none_or(|current| current.thread.id != id);
        if different {
            self.detail_scroll = 0;
        }
        self.detail = Some(detail);
        true
    }

    fn move_selection(&mut self, delta: i32) -> Option<Msg> {
        let len = self.items.len() as i32;
        if len == 0 {
            return None;
        }
        let next = (self.sel as i32 + delta).clamp(0, len - 1) as usize;
        if next == self.sel {
            return None;
        }
        self.sel = next;
        self.selection_msg()
    }

    fn page(&mut self, delta: i32) -> Option<Msg> {
        if self.items.is_empty() {
            return None;
        }
        if self.rows == 0 {
            return self.move_selection(delta);
        }
        let len = self.items.len() as i32;
        let next =
            (self.sel as i32 + delta * self.rows as i32).clamp(0, len - 1) as usize;
        if next != self.sel {
            self.sel = next;
        }
        self.selection_msg()
    }

    fn on_closed_fold(&self) -> bool {
        matches!(self.items.get(self.sel), Some(Row::Closed { .. }))
    }

    /// Enter, `→`, `l` or Space on the closed fold: open or close it.
    fn toggle_closed(&mut self) {
        if !self.on_closed_fold() {
            return;
        }
        self.closed_open = !self.closed_open;
        self.rebuild(Some(&RowKey::Closed));
    }

    /// `←`/`h` on an open closed fold closes it; on a closed thread it moves
    /// up to the fold. Returns whether it moved or closed anything.
    fn leave_fold(&mut self) -> bool {
        if self.on_closed_fold() {
            if self.closed_open {
                self.closed_open = false;
                self.rebuild(Some(&RowKey::Closed));
                return true;
            }
            return false;
        }
        if self.closed_open
            && self.items.get(self.sel).is_some_and(Row::is_closed_thread)
        {
            self.closed_open = false;
            self.rebuild(Some(&RowKey::Closed));
            return true;
        }
        false
    }

    fn scroll_detail(&mut self, delta: i32) {
        let max = self.detail_total.saturating_sub(self.detail_rows);
        let next = (self.detail_scroll as i32 + delta).clamp(0, max as i32);
        self.detail_scroll = next as u16;
    }

    fn list_width(total: u16) -> u16 {
        (total / 3)
            .clamp(24, 56)
            .min(total.saturating_sub(20).max(1))
    }

    fn row_text(&self, row: &Row) -> String {
        match row {
            Row::Thread(thread) => {
                let time = row_clock(thread.updated, self.now_ms);
                let sender = row_sender(&thread.participants, &self.project_slug);
                let count = if thread.count > 1 {
                    format!(" ({})", thread.count)
                } else {
                    String::new()
                };
                if sender.is_empty() {
                    format!("{time}  {}{count}", thread.subject)
                } else {
                    format!("{time}  {sender}  {}{count}", thread.subject)
                }
            }
            Row::Closed { .. } => "closed".to_string(),
        }
    }

    fn detail_lines(&self, width: u16) -> Vec<Line<'static>> {
        let Some(detail) = &self.detail else {
            let text = if self.threads.is_empty() {
                "no mail yet"
            } else {
                "loading…"
            };
            return vec![Line::styled(text, self.theme.muted)];
        };
        let theme = &self.theme;
        let mut lines = Vec::new();
        let width = width.max(1);
        for (i, message) in detail.messages.iter().enumerate() {
            let from = display_address(&message.from, &self.project_slug);
            let bold = Style::new().bold();
            lines.push(Line::from(vec![
                Span::styled(from.to_string(), bold),
                Span::styled(" · ", theme.muted),
                Span::styled(
                    message.kind.as_str(),
                    theme.message_kind_style(message.kind),
                ),
                Span::styled(" · ", theme.muted),
                Span::styled(message_clock(message.created), bold),
            ]));
            if let Ok(doc) = Doc::from_content(
                Path::new(&format!("mail:{}", message.id)),
                &message.body,
            ) {
                lines.extend(markdown_lines(&doc, width, theme));
            }
            if i + 1 < detail.messages.len() {
                lines.push(Line::default());
                lines.push(Line::from(Span::styled(
                    "─".repeat(width as usize),
                    theme.muted.dim(),
                )));
                lines.push(Line::default());
            }
        }
        lines
    }
}

/// Describe a failed mail request in plain words: a refusal, an unreachable
/// server, or a server without the watch routes (too old).
pub(super) fn describe_error(message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    if lower.contains("no such route") {
        return "server is too old (no such route); restart it with `specdev service restart`"
            .to_string();
    }
    if [
        "is not running",
        "did not answer",
        "talking to specdev-server",
        "server unavailable",
        "connection refused",
        "broken pipe",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return "server is unreachable; start it with `specdev service start`"
            .to_string();
    }
    if let Some(rest) = message.strip_prefix("specdev-server: ") {
        let detail = rest
            .rsplit_once(" (")
            .filter(|(_, code)| code.ends_with(')'))
            .map_or(rest, |(detail, _)| detail);
        return format!("server refused: {detail}");
    }
    format!("mail failed: {message}")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

fn local_time(at: i64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|at| at.with_timezone(&chrono::Local))
}

/// The list row's time: `01:43` today, `Dec 15 01:43` on an earlier day,
/// and the year too when it is not this year.
fn row_clock(at: i64, now: i64) -> String {
    use chrono::Datelike;
    let Some(at) = local_time(at) else {
        return "?".to_string();
    };
    let now = local_time(now);
    if now.is_some_and(|now| now.date_naive() == at.date_naive()) {
        at.format("%H:%M").to_string()
    } else if now.is_none_or(|now| now.year() == at.year()) {
        at.format("%b %-d %H:%M").to_string()
    } else {
        at.format("%Y-%m-%d %H:%M").to_string()
    }
}

/// A message header's time, always with the date: `Dec 15 01:43`.
fn message_clock(at: i64) -> String {
    local_time(at)
        .map(|at| at.format("%b %-d %H:%M").to_string())
        .unwrap_or_else(|| "?".to_string())
}

/// An address as the mail screen shows it: local addresses drop the
/// project's own `@slug`; another project's `@slug` stays.
fn display_address<'a>(address: &'a str, project: &str) -> &'a str {
    if !project.is_empty()
        && let Some((name, slug)) = address.rsplit_once('@')
        && slug == project
    {
        return name;
    }
    address
}

/// The sender shown in a thread row: the thread's participants without the
/// local `orch`.
fn row_sender(participants: &[String], project: &str) -> String {
    participants
        .iter()
        .map(|address| display_address(address, project))
        .filter(|shown| *shown != "orch")
        .collect::<Vec<_>>()
        .join(", ")
}

fn ellipsize(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.chars().count() <= width {
        return text.to_string();
    }
    if width == 1 {
        return "…".to_string();
    }
    let kept: String = text.chars().take(width - 1).collect();
    format!("{kept}…")
}

impl Component for MailPane {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let theme = self.theme.clone();
        let active = self.active();
        let stats = self.stats_line(self.now_ms);
        let [stats_area, rest] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)])
                .areas(area);
        f.render_widget(
            Paragraph::new(Line::styled(format!(" {stats}"), theme.muted)),
            stats_area,
        );
        let area = if let Some(error) = &self.error {
            let [error_area, rest] =
                Layout::vertical([Constraint::Length(1), Constraint::Min(0)])
                    .areas(rest);
            f.render_widget(
                Paragraph::new(Line::styled(format!(" {error}"), theme.heading)),
                error_area,
            );
            rest
        } else {
            rest
        };
        let [list_area, detail_area] = Layout::horizontal([
            Constraint::Length(Self::list_width(area.width)),
            Constraint::Min(0),
        ])
        .areas(area);
        let title = if self.stale {
            " mail (stale) "
        } else {
            " mail "
        };
        let list_block =
            pane_block(title, active && self.focus == Focus::Threads, &theme);
        let inner = list_block.inner(list_area);
        self.rows = inner.height;
        let row_width = inner.width as usize;
        let active_list = active && self.focus == Focus::Threads;
        let mut rows: Vec<ListItem> = Vec::new();
        let mut cursor_rows = Vec::new();
        let mut selected_row = None;
        for (i, row) in self.items.iter().enumerate() {
            let selected = i == self.sel;
            let rest = if matches!(row, Row::Closed { .. }) {
                theme.muted.dim()
            } else {
                Style::new()
            };
            let (pointer, pointer_style, style) = if selected && active_list {
                ("▶ ", theme.selection_bar, theme.selection_bar)
            } else if selected {
                ("▶ ", theme.selection, rest)
            } else {
                ("  ", rest, rest)
            };
            cursor_rows.push(rows.len());
            if selected {
                selected_row = Some(rows.len());
            }
            let available = row_width.saturating_sub(pointer.chars().count());
            let mut line = vec![
                Span::styled(pointer, pointer_style),
                Span::styled(ellipsize(&self.row_text(row), available), style),
            ];
            if let Row::Closed { count } = row {
                let folded = !self.closed_open;
                let arrow = if folded { "▸" } else { "▾" };
                let count = if folded {
                    format!("  {count}")
                } else {
                    String::new()
                };
                let fixed = pointer.chars().count() + 2 + count.chars().count();
                let available = row_width.saturating_sub(fixed);
                let text = format!("{arrow} {}", ellipsize("closed", available));
                line = vec![
                    Span::styled(pointer, pointer_style),
                    Span::styled(text, style),
                ];
                if !count.is_empty() {
                    line.push(Span::styled(count, style));
                }
            }
            rows.push(ListItem::new(Line::from(line)));
        }
        let mut state = ListState::default();
        state.select(selected_row);
        let height = inner.height as usize;
        if let Some(selected) = selected_row
            && height > 0
        {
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
        let list = List::new(rows)
            .block(list_block)
            .highlight_style(Style::new());
        f.render_stateful_widget(list, list_area, &mut state);

        let detail_title = match &self.detail {
            Some(detail) => format!(
                " {} · {} ",
                detail.thread.subject,
                detail.thread.status.as_str()
            ),
            None => " thread ".to_string(),
        };
        let detail_block =
            pane_block(detail_title, active && self.focus == Focus::Detail, &theme);
        let detail_inner = detail_block.inner(detail_area);
        f.render_widget(detail_block, detail_area);
        if detail_inner.width < 2 || detail_inner.height == 0 {
            return;
        }
        self.detail_rows = detail_inner.height;
        let content_width = detail_inner
            .width
            .saturating_sub(MESSAGE_MARGIN * 2)
            .min(MESSAGE_WIDTH);
        if content_width == 0 {
            return;
        }
        let lines = self.detail_lines(content_width);
        self.detail_total = lines.len() as u16;
        let max_scroll = self.detail_total.saturating_sub(self.detail_rows);
        self.detail_scroll = self.detail_scroll.min(max_scroll);
        let visible: Vec<Line<'static>> = lines
            .into_iter()
            .skip(self.detail_scroll as usize)
            .collect();
        let content_area = Rect::new(
            detail_inner.x + MESSAGE_MARGIN,
            detail_inner.y,
            content_width,
            detail_inner.height,
        );
        f.render_widget(Paragraph::new(visible), content_area);
    }

    fn query<'a>(&'a self, attr: Attribute) -> Option<QueryResult<'a>> {
        self.props.get_for_query(attr)
    }

    fn attr(&mut self, attr: Attribute, value: AttrValue) {
        self.props.set(attr, value);
    }

    fn state(&self) -> State {
        State::Single(StateValue::Usize(self.sel))
    }

    fn perform(&mut self, cmd: Cmd) -> CmdResult {
        CmdResult::Invalid(cmd)
    }
}

impl AppComponent<Msg, NoUserEvent> for MailPane {
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        let Event::Keyboard(key) = ev else {
            return None;
        };
        if let Some(msg) = quit_now(*key) {
            return Some(msg);
        }
        match key.code {
            Key::Tab | Key::BackTab => return Some(Msg::SwitchScreen),
            Key::Char('q') => return Some(Msg::Quit),
            Key::Char('?') => return Some(Msg::ShowHelp),
            Key::Char('L') => return Some(Msg::ShowLegend),
            Key::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Some(Msg::ShowPalette);
            }
            _ => {}
        }
        match self.focus {
            Focus::Threads => match key.code {
                Key::Up | Key::Char('k') => self.move_selection(-1),
                Key::Down | Key::Char('j') => self.move_selection(1),
                Key::PageUp => self.page(-1),
                Key::PageDown => self.page(1),
                Key::Enter | Key::Right | Key::Char('l') => {
                    if self.on_closed_fold() {
                        self.toggle_closed();
                        None
                    } else if self.cursor_thread_id().is_some() {
                        self.focus = Focus::Detail;
                        None
                    } else {
                        None
                    }
                }
                Key::Char(' ') if self.on_closed_fold() => {
                    self.toggle_closed();
                    None
                }
                Key::Left | Key::Char('h') => {
                    self.leave_fold();
                    None
                }
                Key::Esc => {
                    if self.leave_fold() {
                        None
                    } else {
                        Some(Msg::Quit)
                    }
                }
                _ => None,
            },
            Focus::Detail => match key.code {
                Key::Up | Key::Char('k') => {
                    self.scroll_detail(-1);
                    None
                }
                Key::Down | Key::Char('j') => {
                    self.scroll_detail(1);
                    None
                }
                Key::PageUp => {
                    self.scroll_detail(-(self.detail_rows.max(1) as i32));
                    None
                }
                Key::PageDown => {
                    self.scroll_detail(self.detail_rows.max(1) as i32);
                    None
                }
                Key::Left | Key::Char('h') | Key::Char('<') | Key::Esc => {
                    self.focus = Focus::Threads;
                    None
                }
                _ => None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Palette;
    use specdev_api::routes::{Message, MessageKind, Thread};
    use tuirealm::event::KeyEvent;
    use tuirealm::ratatui::Terminal;
    use tuirealm::ratatui::backend::TestBackend;
    use tuirealm::ratatui::buffer::Buffer;
    use tuirealm::ratatui::style::Modifier;

    fn theme() -> Theme {
        Theme::resolve(&Palette::default()).unwrap()
    }

    /// Local time in milliseconds, pinned to the test's time zone.
    fn local_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
        use chrono::TimeZone;
        chrono::Local
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .single()
            .unwrap()
            .timestamp_millis()
    }

    fn thread(
        id: &str,
        subject: &str,
        participants: &[&str],
        count: usize,
        updated: i64,
        status: ThreadStatus,
    ) -> ThreadSummary {
        ThreadSummary {
            id: id.into(),
            subject: subject.into(),
            participants: participants.iter().map(|p| p.to_string()).collect(),
            count,
            updated,
            status,
        }
    }

    fn message(
        id: &str,
        from: &str,
        to: &str,
        kind: MessageKind,
        body: &str,
        created: i64,
    ) -> Message {
        Message {
            id: id.into(),
            project: "alpha".into(),
            thread: "tabcde".into(),
            from: from.into(),
            to: to.into(),
            kind,
            body: body.into(),
            reply_to: None,
            created,
        }
    }

    fn detail(summary: &ThreadSummary, messages: Vec<Message>) -> ThreadDetail {
        ThreadDetail {
            thread: Thread {
                id: summary.id.clone(),
                project: "alpha".into(),
                subject: summary.subject.clone(),
                task: None,
                participants: summary.participants.clone(),
                status: summary.status,
                created_by: "orch".into(),
                created: summary.updated - 1000,
                updated: summary.updated,
            },
            messages,
        }
    }

    fn key(code: Key) -> Event<NoUserEvent> {
        Event::Keyboard(KeyEvent::from(code))
    }

    fn drawn(
        pane: &mut MailPane,
        width: u16,
        height: u16,
    ) -> (Buffer, Vec<String>) {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| pane.view(f, f.area())).unwrap();
        let buffer = term.backend().buffer().clone();
        let rows = (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect();
        (buffer, rows)
    }

    fn cell_of(_buffer: &Buffer, rows: &[String], needle: &str) -> (u16, u16) {
        let y = rows.iter().position(|r| r.contains(needle)).unwrap();
        let x = rows[y][..rows[y].find(needle).unwrap()].chars().count() as u16;
        (x, y as u16)
    }

    #[test]
    fn threads_are_newest_first_and_closed_threads_fold_under_closed() {
        let mut pane = MailPane::new(theme());
        pane.set_now_ms(local_ms(2026, 12, 17, 12, 0));
        pane.set_project_slug("specdev");
        pane.set_threads(vec![
            thread(
                "tbbbbb",
                "older open",
                &["orch@specdev"],
                1,
                local_ms(2026, 12, 15, 1, 43),
                ThreadStatus::Open,
            ),
            thread(
                "tccccc",
                "closed one",
                &["orch@specdev"],
                2,
                local_ms(2026, 12, 17, 10, 0),
                ThreadStatus::Closed,
            ),
            thread(
                "tccccc2",
                "closed two",
                &["orch@specdev"],
                1,
                local_ms(2026, 12, 17, 9, 0),
                ThreadStatus::Closed,
            ),
            thread(
                "taaaaa",
                "newest open",
                &["orch@specdev", "worker-2@specdev"],
                3,
                local_ms(2026, 12, 17, 1, 43),
                ThreadStatus::Open,
            ),
        ]);
        let (_, rows) = drawn(&mut pane, 120, 20);
        let text = rows.join("\n");
        let newest = text.find("newest open").unwrap();
        let older = text.find("older open").unwrap();
        assert!(newest < older, "newest activity first: {text}");
        assert!(text.contains("01:43  worker-2  newest open (3)"), "{text}");
        assert!(
            !text.contains("closed one"),
            "closed threads folded: {text}"
        );
        assert!(text.contains("▸ closed  2"), "{text}");

        // Open the closed fold: the closed threads appear, newest first.
        pane.sel = 2;
        pane.toggle_closed();
        let (_, rows) = drawn(&mut pane, 120, 20);
        let text = rows.join("\n");
        assert!(text.contains("▾ closed"), "{text}");
        assert!(
            text.find("closed one").unwrap() < text.find("closed two").unwrap(),
            "{text}"
        );
    }

    #[test]
    fn a_thread_renders_its_border_header_messages_and_colored_kinds() {
        let mut pane = MailPane::new(theme());
        pane.set_now_ms(local_ms(2026, 12, 17, 12, 0));
        pane.set_project_slug("specdev");
        let summary = thread(
            "tabcde",
            "nbx4 done",
            &["orch@specdev", "worker-2@specdev"],
            2,
            local_ms(2026, 12, 15, 1, 44),
            ThreadStatus::Open,
        );
        pane.set_threads(vec![summary.clone()]);
        assert_eq!(pane.on(&key(Key::Down)), None);
        assert_eq!(pane.on(&key(Key::Up)), None);
        // The first thread is selected at once; its detail is pushed by the model.
        let mut thread_detail = detail(
            &summary,
            vec![
                message(
                    "m1",
                    "orch@specdev",
                    "worker-2@specdev",
                    MessageKind::Prompt,
                    "Ship the fix.",
                    local_ms(2026, 12, 15, 1, 43),
                ),
                message(
                    "m2",
                    "worker-2@specdev",
                    "orch@specdev",
                    MessageKind::Report,
                    "## Done\n\n- built it\n",
                    local_ms(2026, 12, 15, 1, 44),
                ),
            ],
        );
        thread_detail.thread.participants = summary.participants.clone();
        assert!(pane.receive_detail("tabcde", thread_detail));
        let (buffer, rows) = drawn(&mut pane, 120, 24);
        let text = rows.join("\n");
        assert!(text.contains("┌ nbx4 done · open "), "{text}");
        assert_eq!(
            text.matches("nbx4 done · open").count(),
            1,
            "the title and state appear once, in the border: {text}"
        );
        assert!(!text.contains("orch, worker-2"), "{text}");
        assert!(text.contains("orch · prompt · Dec 15 01:43"), "{text}");
        assert!(text.contains("worker-2 · report · Dec 15 01:44"), "{text}");
        assert!(text.contains("built it"), "{text}");
        let theme = theme();
        let (x, y) = cell_of(&buffer, &rows, "prompt · Dec 15 01:43");
        assert_eq!(buffer[(x, y)].fg, theme.muted.fg.unwrap());
        let (x, y) = cell_of(&buffer, &rows, "report · Dec 15 01:44");
        assert_eq!(buffer[(x, y)].fg, theme.checkbox_done.fg.unwrap());
        let (x, y) = cell_of(&buffer, &rows, "orch · prompt");
        assert!(
            buffer[(x, y)].modifier.contains(Modifier::BOLD),
            "the sender is bold"
        );
        // A blank line and a dim rule separate the messages.
        let lines = pane.detail_lines(74);
        let rule = lines
            .iter()
            .position(|line| {
                line.spans.iter().any(|span| {
                    span.content.chars().count() > 3
                        && span.content.chars().all(|c| c == '─')
                })
            })
            .expect("a rule between messages");
        assert_eq!(lines[rule].spans[0].style, theme.muted.dim());
        assert_eq!(lines[rule - 1].width(), 0);
        assert_eq!(lines[rule + 1].width(), 0);
    }

    #[test]
    fn row_format_shows_time_sender_subject_and_count() {
        let mut pane = MailPane::new(theme());
        pane.set_now_ms(local_ms(2026, 12, 17, 12, 0));
        pane.set_project_slug("specdev");
        let today = thread(
            "t11111",
            "F workflow done",
            &["worker-1@specdev", "orch@specdev"],
            1,
            local_ms(2026, 12, 17, 1, 43),
            ThreadStatus::Open,
        );
        assert_eq!(
            pane.row_text(&Row::Thread(today)),
            "01:43  worker-1  F workflow done"
        );
        let older = thread(
            "t22222",
            "F workflow done",
            &["worker-1@specdev", "orch@specdev"],
            3,
            local_ms(2026, 12, 15, 1, 43),
            ThreadStatus::Open,
        );
        assert_eq!(
            pane.row_text(&Row::Thread(older)),
            "Dec 15 01:43  worker-1  F workflow done (3)"
        );
        let remote = thread(
            "t33333",
            "remote help",
            &["worker-2@other", "orch@specdev"],
            2,
            local_ms(2026, 12, 15, 8, 5),
            ThreadStatus::Open,
        );
        assert_eq!(
            pane.row_text(&Row::Thread(remote)),
            "Dec 15 08:05  worker-2@other  remote help (2)"
        );
    }

    #[test]
    fn message_text_wraps_at_100_columns_with_a_two_column_margin() {
        let mut pane = MailPane::new(theme());
        pane.set_now_ms(local_ms(2026, 12, 17, 12, 0));
        pane.set_project_slug("specdev");
        let summary = thread(
            "t11111",
            "wrap",
            &["orch@specdev", "worker-1@specdev"],
            1,
            local_ms(2026, 12, 17, 1, 43),
            ThreadStatus::Open,
        );
        pane.set_threads(vec![summary.clone()]);
        let body = (0..80).map(|n| format!("word{n:02} ")).collect::<String>();
        let thread_detail = detail(
            &summary,
            vec![message(
                "m1",
                "worker-1@specdev",
                "orch@specdev",
                MessageKind::Note,
                &body,
                local_ms(2026, 12, 17, 1, 43),
            )],
        );
        assert!(pane.receive_detail("t11111", thread_detail));
        let (_, rows) = drawn(&mut pane, 200, 30);
        let detail_left = MailPane::list_width(200) as usize;
        let content_left = detail_left + 1 + MESSAGE_MARGIN as usize;
        let header_y = rows
            .iter()
            .position(|row| row.contains("worker-1 · note ·"))
            .expect("the message header");
        let header = &rows[header_y];
        assert_eq!(
            header[..header.rfind("worker-1 · note ·").unwrap()]
                .chars()
                .count(),
            content_left,
            "the message text starts two columns inside the pane: {header:?}"
        );
        let body_widths: Vec<usize> = rows
            .iter()
            .filter(|row| row.contains("word"))
            .map(|row| {
                let detail: String = row
                    .chars()
                    .skip(detail_left + 1)
                    .take(200 - detail_left - 2)
                    .collect();
                detail
                    .trim_end()
                    .chars()
                    .count()
                    .saturating_sub(MESSAGE_MARGIN as usize)
            })
            .collect();
        assert!(body_widths.len() > 1, "the body wraps: {rows:#?}");
        assert!(
            body_widths
                .iter()
                .all(|&width| width <= MESSAGE_WIDTH as usize),
            "the body stays within 100 columns: {body_widths:?}"
        );
        assert!(
            body_widths.iter().any(|&width| width > 90),
            "the body uses the width up to about 100 columns: {body_widths:?}"
        );

        // Paragraph breaks inside one message stay as blank lines.
        let paragraphs = detail(
            &summary,
            vec![message(
                "m2",
                "worker-1@specdev",
                "orch@specdev",
                MessageKind::Note,
                "First paragraph.\n\nSecond paragraph.\n",
                local_ms(2026, 12, 17, 1, 43),
            )],
        );
        assert!(pane.receive_detail("t11111", paragraphs));
        let lines = pane.detail_lines(MESSAGE_WIDTH);
        let first = lines
            .iter()
            .position(|line| line.to_string() == "First paragraph.")
            .unwrap();
        let second = lines
            .iter()
            .position(|line| line.to_string() == "Second paragraph.")
            .unwrap();
        assert_eq!(second, first + 2, "a blank line keeps the paragraphs apart");
        assert_eq!(lines[first + 1].width(), 0);
    }

    #[test]
    fn keys_switch_screen_move_fold_and_scroll_the_thread() {
        let mut pane = MailPane::new(theme());
        assert_eq!(pane.on(&key(Key::Tab)), Some(Msg::SwitchScreen));
        assert_eq!(pane.on(&key(Key::BackTab)), Some(Msg::SwitchScreen));
        pane.set_threads(vec![
            thread("t11111", "open", &["orch"], 1, 20, ThreadStatus::Open),
            thread("t22222", "closed", &["orch"], 1, 10, ThreadStatus::Closed),
        ]);
        // Move to the fold row and open it.
        assert_eq!(pane.on(&key(Key::Down)), None);
        assert!(pane.on_closed_fold());
        assert_eq!(pane.on(&key(Key::Enter)), None);
        assert!(pane.closed_open);
        // Its thread is now below the fold; `←` on that thread closes the
        // fold and returns to the fold row.
        assert_eq!(pane.on(&key(Key::Down)), Some(Msg::MailSelect));
        assert_eq!(pane.cursor_thread_id(), Some("t22222"));
        assert_eq!(pane.on(&key(Key::Left)), None);
        assert!(!pane.closed_open);
        assert!(pane.on_closed_fold());
        assert_eq!(pane.on(&key(Key::Char(' '))), None);
        assert!(pane.closed_open);
    }

    #[test]
    fn detail_scrolls_when_focused_and_clamps_at_the_ends() {
        let mut pane = MailPane::new(theme());
        let summary =
            thread("t11111", "long", &["orch"], 1, 20, ThreadStatus::Open);
        pane.set_threads(vec![summary.clone()]);
        let body = (0..40).map(|n| format!("line {n}\n\n")).collect::<String>();
        let thread_detail = detail(
            &summary,
            vec![message("m1", "orch", "all", MessageKind::Note, &body, 20)],
        );
        assert!(pane.receive_detail("t11111", thread_detail));
        let (_, rows) = drawn(&mut pane, 100, 12);
        let before = rows.join("\n");
        assert!(before.contains("line 0"), "{before}");
        // Threads have the keys: neither j nor PageDown scrolls the detail.
        assert_eq!(pane.on(&key(Key::Char('j'))), None);
        assert_eq!(pane.detail_scroll, 0);
        // → focuses the detail; moving scrolls and stops at the bottom.
        assert_eq!(pane.on(&key(Key::Right)), None);
        assert_eq!(pane.focus, Focus::Detail);
        for _ in 0..100 {
            pane.on(&key(Key::Down));
        }
        let max = pane.detail_total.saturating_sub(pane.detail_rows);
        assert_eq!(pane.detail_scroll, max);
        let (_, rows) = drawn(&mut pane, 100, 12);
        let after = rows.join("\n");
        assert!(after.contains("line 39"), "{after}");
        assert!(!after.contains("line 0"), "{after}");
        // ← returns to the thread list; PageUp/PageDown move threads.
        assert_eq!(pane.on(&key(Key::Left)), None);
        assert_eq!(pane.focus, Focus::Threads);
    }

    #[test]
    fn stats_line_counts_threads_and_reports_the_last_activity() {
        let mut pane = MailPane::new(theme());
        let now = local_ms(2026, 12, 17, 12, 0);
        pane.set_now_ms(now);
        assert_eq!(pane.stats_line(now), "no mail yet");
        let _ = pane.set_threads(vec![
            thread(
                "t11111",
                "open one",
                &["orch"],
                3,
                now - 5 * 60_000,
                ThreadStatus::Open,
            ),
            thread(
                "t22222",
                "closed one",
                &["orch"],
                2,
                now - 10 * 60_000,
                ThreadStatus::Closed,
            ),
        ]);
        assert_eq!(
            pane.stats_line(now),
            "2 threads · 1 open · 1 closed · 5 messages · last 5m ago"
        );
        let (_, rows) = drawn(&mut pane, 120, 20);
        assert!(
            rows[0].contains(
                "2 threads · 1 open · 1 closed · 5 messages · last 5m ago"
            ),
            "{:?}",
            rows[0]
        );
    }

    #[test]
    fn mail_errors_are_described_in_plain_words() {
        assert_eq!(
            describe_error(
                "specdev-server: missing specdev-agent header; call the server through the specdev CLI with --as <name> or SPECDEV_AGENT (bad_request)"
            ),
            "server refused: missing specdev-agent header; call the server through the specdev CLI with --as <name> or SPECDEV_AGENT"
        );
        assert_eq!(
            describe_error(
                "specdev-server is not running (no server at /tmp/s.sock); start it with `specdev service start`"
            ),
            "server is unreachable; start it with `specdev service start`"
        );
        assert_eq!(
            describe_error("server unavailable"),
            "server is unreachable; start it with `specdev service start`"
        );
        assert_eq!(
            describe_error(
                "specdev-server: no such route; the CLI and specdev-server versions may not match (not_found)"
            ),
            "server is too old (no such route); restart it with `specdev service restart`"
        );
        assert!(specdev_api::routes::valid_agent(
            crate::tui::app::MAIL_AGENT
        ));
    }
}

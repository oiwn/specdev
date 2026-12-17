//! A stored task's dedicated view: a compact header, the normal Markdown
//! document view, and the newest history entries. This module owns no writes;
//! the model uses its cursor and source-line API to queue remote edits.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use specdev_api::task::{Status, Task, TaskEvent};
use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, Key, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::layout::Rect;
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{Paragraph, Widget, Wrap};
use tuirealm::state::{State, StateValue};

use crate::md::{self, DocKind};
use crate::task::{EventWording, event_clock, event_words, local_zone};

use super::app::{Msg, pane_block};
use super::browser::task_name;
use super::doc::Doc;
use super::stats::age;
use super::theme::{TaskState, Theme};
use super::view::DocView;

/// How much history the collapsed timeline keeps when nobody chooses a limit.
pub const DEFAULT_TIMELINE_LIMIT: usize = 5;

/// One task checkbox and the source line a body patch would change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckboxTarget {
    /// The enclosing `##` heading; empty before the first level-two heading.
    pub section: String,
    /// Zero-based position among checkboxes in that section, from `md::outline`.
    pub index: usize,
    /// One-based line in the task body.
    pub line: usize,
    pub checked: bool,
    /// Matching list block and item in the document view.
    pub block: usize,
    pub item: usize,
}

/// The stored-task pane. Its body cursor is the existing document cursor, so
/// blocks, list items, paging, and remark targeting behave exactly as they do
/// for a Markdown file.
pub struct StoredTaskView {
    props: Props,
    theme: Theme,
    task: Option<Task>,
    doc: Option<Doc>,
    body: DocView,
    header: Vec<Line<'static>>,
    /// The clock the creation age is measured against, refreshed with the
    /// task; tests pin it through `set_now_ms`.
    now_ms: i64,
    checkboxes: Vec<CheckboxTarget>,
    events: Vec<TaskEvent>,
    timeline: Vec<Line<'static>>,
    timeline_title: Line<'static>,
    timeline_limit: usize,
}

impl StoredTaskView {
    pub fn new(theme: Theme) -> Self {
        Self {
            props: Props::default(),
            body: DocView::new(theme.clone()),
            theme,
            task: None,
            doc: None,
            header: Vec::new(),
            now_ms: current_ms(),
            checkboxes: Vec::new(),
            events: Vec::new(),
            timeline: Vec::new(),
            timeline_title: Line::raw("Timeline · no events"),
            timeline_limit: DEFAULT_TIMELINE_LIMIT,
        }
    }

    /// Swap the palette without remounting: the body cursor and scroll stay,
    /// and the header and timeline are restyled from the same task.
    pub fn set_theme(&mut self, theme: Theme) {
        self.body.set_theme(theme.clone());
        self.theme = theme;
        if let Some(task) = self.task.clone() {
            let outline = md::outline(&task.body);
            self.header = header_lines(&task, &outline, &self.theme, self.now_ms);
        }
        self.rebuild_timeline();
    }

    /// Show or hide the body's source-line gutter (`[tui] gutter`). The
    /// header, wait line and timeline never carry one.
    pub fn set_gutter(&mut self, gutter: bool) {
        self.body.set_gutter(gutter);
    }

    /// Show a task and its history, with the body cursor at the top.
    pub fn open(&mut self, task: Task, events: Vec<TaskEvent>) {
        let doc = self.replace(task, events);
        self.body.open(doc);
    }

    /// Refresh a task while keeping the cursor on the same body block.
    pub fn reload(&mut self, task: Task, events: Vec<TaskEvent>) {
        let doc = self.replace(task, events);
        self.body.reload(doc);
    }

    /// Number of newest events shown; older events remain counted in the title.
    #[cfg(test)]
    pub fn set_timeline_limit(&mut self, limit: usize) {
        self.timeline_limit = limit;
        self.rebuild_timeline();
    }

    /// Pin the clock the header's creation age is measured against.
    #[cfg(test)]
    pub fn set_now_ms(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
        if let Some(task) = self.task.clone() {
            let outline = md::outline(&task.body);
            self.header = header_lines(&task, &outline, &self.theme, self.now_ms);
        }
    }

    /// The version a later mutation must name.
    pub fn version(&self) -> u64 {
        self.task.as_ref().map_or(0, |task| task.version)
    }

    pub fn task(&self) -> Option<&Task> {
        self.task.as_ref()
    }

    /// Every checkbox in body order, with its section-local index and line.
    #[cfg(test)]
    pub fn checkboxes(&self) -> &[CheckboxTarget] {
        &self.checkboxes
    }

    /// The document cursor: block index and, in item mode, item index.
    pub fn target(&self) -> Option<(usize, Option<usize>)> {
        self.body.target()
    }

    pub fn in_item_mode(&self) -> bool {
        self.body.in_item_mode()
    }

    /// Leave item mode; returns whether there was a list to leave.
    pub fn leave_items(&mut self) -> bool {
        self.body.leave_items()
    }

    /// The block under the cursor.
    #[cfg(test)]
    pub fn block_under_cursor(&self) -> Option<&super::doc::VBlock> {
        let (block, _) = self.target()?;
        self.doc.as_ref()?.blocks.get(block)
    }

    /// The parsed in-memory body. Its synthetic path is only a view label.
    pub fn body_doc(&self) -> Option<&Doc> {
        self.doc.as_ref()
    }

    /// The checkbox under an item cursor, if there is one.
    pub fn selected_checkbox(&self) -> Option<&CheckboxTarget> {
        let (block, item) = self.target()?;
        let item = item?;
        self.checkboxes
            .iter()
            .find(|checkbox| checkbox.block == block && checkbox.item == item)
    }

    fn replace(&mut self, task: Task, events: Vec<TaskEvent>) -> Doc {
        let doc = self.set_task(task);
        self.events = events;
        self.rebuild_timeline();
        doc
    }

    /// Mark predicted source lines without replacing the task again.
    pub fn set_muted_lines(&mut self, lines: &[usize]) {
        self.body.set_muted_lines(lines);
    }

    fn set_task(&mut self, task: Task) -> Doc {
        let outline = md::outline(&task.body);
        let doc = body_doc(&task.id, &task.body);
        self.checkboxes = checkbox_targets(&doc, &outline);
        self.now_ms = current_ms();
        self.header = header_lines(&task, &outline, &self.theme, self.now_ms);
        self.task = Some(task);
        self.doc = Some(doc.clone());
        doc
    }

    fn rebuild_timeline(&mut self) {
        struct Entry<'a> {
            first: &'a TaskEvent,
            last: &'a TaskEvent,
            words: String,
            wording: Option<EventWording>,
            section: Option<&'a str>,
            count: usize,
        }

        self.events.sort_by_key(|event| event.at);
        let mut entries: Vec<Entry<'_>> = Vec::new();
        for event in &self.events {
            let (words, group) = event_words(event.kind, &event.data);
            let (wording, section) = group.unzip();
            if let Some(entry) = entries.last_mut()
                && wording.is_some()
                && entry.wording == wording
                && entry.first.actor == event.actor
            {
                entry.last = event;
                entry.count += 1;
                if entry.section != section {
                    entry.section = None;
                }
            } else {
                entries.push(Entry {
                    first: event,
                    last: event,
                    words,
                    wording,
                    section,
                    count: 1,
                });
            }
        }
        let total = self.events.len();
        let hidden_lines = entries.len().saturating_sub(self.timeline_limit);
        let hidden_events: usize = entries[..hidden_lines]
            .iter()
            .map(|entry| entry.count)
            .sum();
        self.timeline = entries
            .into_iter()
            .skip(hidden_lines)
            .map(|entry| {
                let clock = timeline_clock(entry.first.at, entry.last.at);
                let muted =
                    entry.first.actor == "operator" && entry.wording.is_some();
                let style = if muted {
                    self.theme.muted
                } else {
                    self.theme.dialog
                };
                let mut words = entry.words;
                match (entry.count, entry.wording) {
                    (1, _) => {}
                    (count, Some(EventWording::Remark)) => {
                        words = format!("{count} remarks");
                        if let Some(section) = entry.section {
                            words.push_str(&format!(" on {section}"));
                        }
                    }
                    (count, Some(EventWording::Tick(checked))) => {
                        let verb = EventWording::tick_verb(checked);
                        words = format!("{verb} {count} items");
                        if let Some(section) = entry.section {
                            words.push_str(&format!(" in {section}"));
                        }
                    }
                    (_, None) => {}
                }
                let mut spans = vec![
                    Span::styled(clock, self.theme.muted),
                    Span::raw(" "),
                    Span::styled(
                        entry.first.actor.clone(),
                        if muted { style } else { Default::default() },
                    ),
                    Span::raw(" "),
                    Span::styled(words, style),
                ];
                if entry.count == 1
                    && let Some(first) = entry.first.body.lines().next()
                {
                    spans.push(Span::raw(format!(": {first}")));
                }
                Line::from(spans)
            })
            .collect();
        let zone = local_zone();
        let shown = self.timeline.len();
        let events = if total == 1 { "event" } else { "events" };
        let detail = match (total, hidden_lines) {
            (0, _) => "no events".to_string(),
            (_, 0) if shown == total => format!("{total} {events} · {zone}"),
            (_, 0) => {
                let unit = if shown == 1 { "line" } else { "lines" };
                format!("{shown} {unit} · {total} {events} · {zone}")
            }
            _ => format!(
                "last {shown} of {total} · {hidden_events} earlier · {zone}"
            ),
        };
        self.timeline_title = Line::from(vec![
            Span::styled("Timeline", self.theme.heading),
            Span::raw(format!(" · {detail}")),
        ]);
    }

    fn active(&self) -> bool {
        [Attribute::Focus, Attribute::AlwaysActive]
            .into_iter()
            .any(|attr| matches!(self.props.get(attr), Some(AttrValue::Flag(true))))
    }
}

fn timeline_clock(first: i64, last: i64) -> String {
    let start = event_clock(first);
    if first == last {
        return start;
    }
    let end = event_clock(last);
    if start == end {
        return start;
    }
    let start_day = start.rsplit_once(' ').map(|(day, _)| day);
    let (end_day, time) = end.rsplit_once(' ').unzip();
    let end = if start_day == end_day {
        time.unwrap_or(&end)
    } else {
        &end
    };
    format!("{start}–{end}")
}

impl Component for StoredTaskView {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let active = self.active();
        let title = self.task.as_ref().map_or_else(
            || " stored task ".to_string(),
            |task| format!(" {} · {} ", task.id, task.title),
        );
        let block = pane_block(title, active, &self.theme);
        let inner = block.inner(area);
        f.render_widget(block, area);
        if inner.width < 4 || inner.height == 0 {
            return;
        }
        if self.task.is_none() {
            f.render_widget(
                Paragraph::new("select a stored task").style(self.theme.muted),
                inner,
            );
            return;
        }

        // Keep the metadata and collapsed history fixed; only the body scrolls.
        self.body.attr(Attribute::Focus, AttrValue::Flag(active));
        self.body
            .attr(Attribute::AlwaysActive, AttrValue::Flag(active));
        let header = header_for_width(&self.header, usize::from(inner.width));
        let header = Paragraph::new(header).wrap(Wrap { trim: false });
        let buffer = f.buffer_mut();
        header.render(inner, buffer);
        // Ratatui's line-count API is unstable. Measuring the rendered rows
        // keeps wrapped metadata from being clipped without depending on it.
        let header_height = (0..inner.height)
            .rev()
            .find(|&row| {
                (inner.x..inner.right())
                    .any(|x| buffer[(x, inner.y + row)].symbol() != " ")
            })
            .map_or(0, |row| row + 1);

        let timeline_height = u16::try_from(self.timeline.len() + 1)
            .unwrap_or(u16::MAX)
            .min(inner.height.saturating_sub(header_height));
        let timeline_top = inner.bottom().saturating_sub(timeline_height);
        let body_top = inner.y.saturating_add(header_height).saturating_add(1);
        if timeline_top > body_top {
            self.body.view(
                f,
                Rect::new(inner.x, body_top, inner.width, timeline_top - body_top),
            );
        }
        if timeline_height > 0 {
            let mut timeline = Vec::with_capacity(self.timeline.len() + 1);
            timeline.push(self.timeline_title.clone());
            timeline.extend(self.timeline.iter().cloned());
            f.render_widget(
                Paragraph::new(timeline),
                Rect::new(inner.x, timeline_top, inner.width, timeline_height),
            );
        }
    }

    fn query<'a>(&'a self, attr: Attribute) -> Option<QueryResult<'a>> {
        self.props.get_for_query(attr)
    }

    fn attr(&mut self, attr: Attribute, value: AttrValue) {
        self.props.set(attr, value);
    }

    fn state(&self) -> State {
        self.target().map_or(State::None, |(block, _)| {
            State::Single(StateValue::Usize(block))
        })
    }

    fn perform(&mut self, cmd: Cmd) -> CmdResult {
        CmdResult::Invalid(cmd)
    }
}

impl AppComponent<Msg, NoUserEvent> for StoredTaskView {
    /// Reuse document navigation. The model interprets editing messages through
    /// this view's task, version, checkbox, and block APIs; no write happens here.
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        if let Event::Keyboard(key) = ev {
            match key.code {
                Key::Char(' ') => return Some(Msg::TickCursor),
                Key::Char('a') => return Some(Msg::ApproveTask),
                _ => {}
            }
        }
        self.body.on(ev)
    }
}

/// A stored task's body as a `Doc`, parsed in memory; the synthetic path
/// is only a label and is never read or written. The view and the store
/// worker parse it the same way, so block and item indices agree.
pub(super) fn body_doc(id: &str, body: &str) -> Doc {
    Doc::from_content(&PathBuf::from(format!("task:{id}")), body)
        .expect("an in-memory task body has no I/O errors")
}

fn header_lines(
    task: &Task,
    outline: &md::Outline,
    theme: &Theme,
    now_ms: i64,
) -> Vec<Line<'static>> {
    let mut status = task.stage.map_or_else(
        || task.status.to_string(),
        |stage| format!("{}/{stage}", task.status),
    );
    // Approval is the gate from draft to ready, so only a draft wears it:
    // every task past draft was approved to get there.
    let state = TaskState::of(task.status, task.stage, task.approved);
    if state == TaskState::ApprovedDraft {
        status.push_str(" · approved");
    }
    let labels = if task.labels.is_empty() {
        "-".to_string()
    } else {
        task.labels.join(", ")
    };
    // Named as `task show` and `task list` name the same field.
    let owner = task.assignee.as_deref().unwrap_or("-");
    let name = task_name(task);
    let identity = if name == task.id {
        name.to_string()
    } else {
        format!("{} · {name}", task.id)
    };
    // The icon of the list row leads; the words stay, as `task show` writes
    // them. The creation time and its age lead the very first line.
    let mut lines = vec![
        Line::from(vec![
            Span::styled(created_clock(task.created), theme.muted),
            Span::styled(" · ", theme.muted),
            Span::styled(age(now_ms, task.created), theme.muted.dim()),
            Span::raw("  "),
            Span::styled(task.title.clone(), theme.heading),
        ]),
        Line::from(vec![
            Span::styled(state.icon().glyph, theme.task_style(state)),
            Span::raw(" "),
            Span::styled(
                format!(
                    "{identity} · {status} · {} · {} · v{}",
                    task.kind, task.priority, task.version
                ),
                theme.selection,
            ),
        ]),
    ];
    if let Some(wait) = wait_line(task) {
        lines.push(Line::styled(wait, theme.muted.dim()));
    }
    lines.push(Line::styled(
        format!(
            "owner: {owner} · labels: {labels} · scope: {} · attempts: {} · risk: {}",
            task.scope.len(),
            task.attempts,
            task.risk
        ),
        theme.muted,
    ));
    lines.push(Line::styled(
        format!(
            "plan: {} · acceptance: {}",
            progress(outline.checkbox_counts_in("Plan")),
            progress(outline.checkbox_counts_in("Acceptance"))
        ),
        theme.dialog,
    ));
    lines
}

fn current_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// The creation time in local time, `2026-12-16 14:05`.
fn created_clock(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "?".into())
}

/// The header fitted to the pane: the title on the first line shortens with
/// `…` rather than push the creation time off or wrap under it.
fn header_for_width(header: &[Line<'static>], width: usize) -> Vec<Line<'static>> {
    let mut lines = header.to_vec();
    let Some(first) = lines.first_mut() else {
        return lines;
    };
    if first.width() <= width || first.spans.is_empty() {
        return lines;
    }
    // `header_lines` ends the first line with the gap and the title.
    let title = first.spans.pop().expect("the first line has a title");
    if first.spans.last().is_some_and(|span| span.content == "  ") {
        first.spans.pop();
    }
    let prefix_width: usize = first.spans.iter().map(Span::width).sum();
    let available = width.saturating_sub(prefix_width);
    if available == 0 {
        return lines;
    }
    let text = if available >= 3 {
        format!(
            "  {}",
            ellipsize_width(title.content.as_ref(), available - 2)
        )
    } else {
        "…".to_string()
    };
    first.spans.push(Span::styled(text, title.style));
    lines
}

/// `text` cut to `width` columns, ending in `…` when anything was dropped.
fn ellipsize_width(text: &str, width: usize) -> String {
    if Span::raw(text.to_string()).width() <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let cell = Span::raw(ch.to_string()).width();
        if used + cell + 1 > width {
            break;
        }
        out.push(ch);
        used += cell;
    }
    out.push('…');
    out
}

fn wait_line(task: &Task) -> Option<String> {
    match task.status {
        Status::Draft if task.approved => {
            Some("approved: waits for the agent".to_string())
        }
        Status::Draft => Some("waits for your approval (a)".to_string()),
        Status::Ready => Some("waits to start".to_string()),
        Status::InProgress => Some(task.stage.map_or_else(
            || "in progress".to_string(),
            |stage| format!("in progress ({stage})"),
        )),
        Status::Approval => Some("waits for your acceptance".to_string()),
        Status::Blocked => Some(format!(
            "blocked: {}",
            task.blocked_reason.as_deref().unwrap_or("-")
        )),
        Status::Done | Status::Dropped => None,
    }
}

fn progress((done, total): (usize, usize)) -> String {
    format!("{done}/{total}")
}

fn checkbox_targets(doc: &Doc, outline: &md::Outline) -> Vec<CheckboxTarget> {
    let mut checkboxes = outline.checkboxes.iter().peekable();
    let mut section = String::new();
    let mut index = 0;
    let mut out = Vec::with_capacity(outline.checkboxes.len());
    for heading in &outline.headings {
        while checkboxes
            .peek()
            .is_some_and(|box_| box_.line < heading.line)
        {
            let checkbox = checkboxes.next().expect("peeked checkbox");
            push_checkbox(&mut out, doc, &section, index, checkbox);
            index += 1;
        }
        if heading.level <= 2 {
            section = if heading.level == 2 {
                heading.text.clone()
            } else {
                String::new()
            };
            index = 0;
        }
    }
    for checkbox in checkboxes {
        push_checkbox(&mut out, doc, &section, index, checkbox);
        index += 1;
    }
    out
}

fn push_checkbox(
    out: &mut Vec<CheckboxTarget>,
    doc: &Doc,
    section: &str,
    index: usize,
    checkbox: &md::Checkbox,
) {
    if let Some((block, item)) = checkbox_location(doc, checkbox.line) {
        out.push(CheckboxTarget {
            section: section.to_string(),
            index,
            line: checkbox.line,
            checked: checkbox.checked,
            block,
            item,
        });
    }
}

fn checkbox_location(doc: &Doc, line: usize) -> Option<(usize, usize)> {
    doc.blocks.iter().enumerate().find_map(|(block, vb)| {
        let DocKind::List { items } = &vb.md.kind else {
            return None;
        };
        items
            .iter()
            .position(|item| item.line == line)
            .map(|item| (block, item))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Palette;
    use chrono::TimeZone;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use specdev_api::task::{EventKind, Stage};
    use tuirealm::event::{Key, KeyEvent};

    const BODY: &str = "\
## Plan

- [x] one
- [x] two
- [x] three
- [ ] four
- [ ] five

## Acceptance

- [x] renders
- [ ] edits later

## Notes

A paragraph.

^^^ operator remark
";

    fn theme() -> Theme {
        Theme::resolve(&Palette::default()).unwrap()
    }

    fn task() -> Task {
        Task {
            id: "k7f3".into(),
            project: "specdev".into(),
            slug: None,
            title: "Stored task view".into(),
            kind: specdev_api::task::Kind::Feature,
            status: Status::InProgress,
            stage: Some(Stage::Verify),
            priority: specdev_api::task::Priority::P1,
            risk: specdev_api::task::Risk::Safe,
            grade: Some("M".into()),
            labels: vec!["api".into(), "tui".into()],
            assignee: Some("worker-1".into()),
            parent: None,
            source: None,
            scope: vec!["src/tui".into(), "src/task".into()],
            body: BODY.into(),
            goal: String::new(),
            plan: String::new(),
            acceptance: String::new(),
            review: String::new(),
            summary: String::new(),
            attempts: 2,
            blocked_reason: None,
            approved: false,
            approved_scope: Vec::new(),
            baseline: Vec::new(),
            created: 1,
            updated: 2,
            version: 12,
        }
    }

    /// Today at the given time, so the timeline shows the bare clock.
    fn at(hour: u32, minute: u32) -> i64 {
        let today = chrono::Local::now().date_naive();
        chrono::Local
            .from_local_datetime(&today.and_hms_opt(hour, minute, 0).unwrap())
            .earliest()
            .unwrap()
            .timestamp_millis()
    }

    fn event(at: i64, actor: &str, kind: EventKind, body: &str) -> TaskEvent {
        TaskEvent {
            id: format!("event-{at}"),
            task: "k7f3".into(),
            at,
            actor: actor.into(),
            kind,
            body: body.into(),
            data: serde_json::Value::Null,
        }
    }

    fn events() -> Vec<TaskEvent> {
        vec![
            event(
                at(9, 14),
                "worker-2",
                EventKind::Report,
                "newest report\nsecond line",
            ),
            event(at(9, 11), "orch", EventKind::Created, ""),
            event(
                at(9, 13),
                "worker-1",
                EventKind::Comment,
                "tail comment\nignored",
            ),
            event(at(9, 12), "orch", EventKind::Transition, ""),
        ]
    }

    fn drawn(
        view: &mut StoredTaskView,
        width: u16,
        height: u16,
    ) -> (Buffer, Vec<String>) {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| view.view(f, f.area())).unwrap();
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

    fn key(code: Key) -> Event<NoUserEvent> {
        Event::Keyboard(KeyEvent::from(code))
    }

    #[test]
    fn timeline_names_what_a_set_changed() {
        let mut view = StoredTaskView::new(theme());
        let mut set = event(at(10, 5), "operator", EventKind::Set, "");
        set.data = serde_json::json!({"fields": ["priority", "labels"]});
        view.open(task(), vec![set]);
        let (_, rows) = drawn(&mut view, 120, 40);
        let screen = rows.join("\n");
        assert!(
            screen.contains("10:05 operator set priority, labels"),
            "{screen}"
        );
        assert!(!screen.contains("set:"), "{screen}");
    }

    #[test]
    fn timeline_folds_adjacent_remarks_by_actor_before_limiting() {
        let remark = |minute, actor, section, action| {
            let mut event = event(at(10, minute), actor, EventKind::Set, "");
            event.data = serde_json::json!({"fields": ["body"], "intent": {
                "kind": "remark", "action": action, "section": section
            }});
            event
        };
        let mut view = StoredTaskView::new(theme());
        view.open(
            task(),
            vec![
                remark(0, "operator", "Plan", "add"),
                remark(1, "operator", "Plan", "reword"),
                remark(1, "operator", "Plan", "delete"),
                remark(2, "worker-1", "Plan", "add"),
                remark(3, "operator", "Plan", "add"),
                remark(4, "operator", "Review", "add"),
            ],
        );
        assert_eq!(view.timeline.len(), 3);
        assert_eq!(
            view.timeline[0].to_string(),
            "10:00–10:01 operator 3 remarks on Plan"
        );
        assert_eq!(
            view.timeline[1].to_string(),
            "10:02 worker-1 remark on Plan"
        );
        assert_eq!(
            view.timeline[2].to_string(),
            "10:03–10:04 operator 2 remarks"
        );
        assert!(
            view.timeline_title
                .to_string()
                .contains("3 lines · 6 events")
        );
        assert_eq!(
            view.timeline[0].spans.last().unwrap().style,
            view.theme.muted
        );
        assert_eq!(
            view.timeline[1].spans.last().unwrap().style,
            view.theme.dialog
        );
        view.set_timeline_limit(2);
        assert_eq!(view.timeline.len(), 2);
        assert!(
            view.timeline_title
                .to_string()
                .contains("last 2 of 6 · 3 earlier")
        );
    }

    #[test]
    fn timeline_folds_ticks_and_mutes_operator_body_intents() {
        let tick = |minute, checked| {
            let mut event = event(at(10, minute), "operator", EventKind::Set, "");
            event.data = serde_json::json!({"fields": ["body"], "intent": {
                "kind": "tick", "section": "Acceptance", "index": 2,
                "text": "cargo test passes", "checked": checked
            }});
            event
        };
        let mut view = StoredTaskView::new(theme());
        let mut legacy = event(at(10, 6), "operator", EventKind::Set, "");
        legacy.data = serde_json::json!({"fields": ["body"]});
        view.open(
            task(),
            vec![
                tick(0, true),
                tick(1, true),
                tick(2, true),
                tick(3, true),
                tick(4, false),
                legacy,
            ],
        );
        assert_eq!(view.timeline.len(), 3);
        assert_eq!(
            view.timeline[0].to_string(),
            "10:00–10:03 operator ticked 4 items in Acceptance"
        );
        assert_eq!(
            view.timeline[1].to_string(),
            "10:04 operator unticked Acceptance 2 \"cargo test passes\""
        );
        assert_eq!(
            view.timeline[0].spans.last().unwrap().style,
            view.theme.muted
        );
        assert_eq!(
            view.timeline[1].spans.last().unwrap().style,
            view.theme.muted
        );
        assert_eq!(
            view.timeline[2].spans.last().unwrap().style,
            view.theme.dialog
        );
    }

    #[test]
    fn renders_header_markdown_and_timeline_tail() {
        let mut view = StoredTaskView::new(theme());
        view.attr(Attribute::Focus, AttrValue::Flag(true));
        view.open(task(), events());
        view.set_timeline_limit(2);
        let (buffer, rows) = drawn(&mut view, 120, 40);
        let screen = rows.join("\n");
        for text in [
            "Stored task view",
            "⊤ k7f3 · in-progress/verify · feature · p1 · v12",
            "in progress (verify)",
            "owner: worker-1",
            "labels: api, tui",
            "scope: 2",
            "attempts: 2",
            "plan: 3/5 · acceptance: 1/2",
            "[x] one",
            "[ ] four",
            "^^^ operator remark",
            "Timeline · last 2 of 4 · 2 earlier",
            "09:13 worker-1 comment: tail comment",
            "09:14 worker-2 report: newest report",
            "earlier · UTC",
        ] {
            assert!(screen.contains(text), "`{text}` missing:\n{screen}");
        }
        // The icon that leads the list row leads the header too, in its color.
        let row = rows
            .iter()
            .position(|row| row.contains("in-progress/verify"))
            .unwrap();
        assert_eq!(buffer[(1, row as u16)].symbol(), "⊤");
        assert_eq!(
            buffer[(1, row as u16)].fg,
            view.theme.task_in_progress.fg.unwrap()
        );
        assert_eq!(buffer[(3, row as u16)].fg, view.theme.selection.fg.unwrap());
        assert!(
            !screen.contains("assignee:"),
            "the header names the owner as the CLI does:\n{screen}"
        );
        let tail = rows
            .iter()
            .position(|row| row.contains("09:13 worker-1"))
            .unwrap();
        let newest = rows
            .iter()
            .position(|row| row.contains("09:14 worker-2"))
            .unwrap();
        assert!(tail < newest, "newest event must be last: {rows:#?}");
        assert!(!screen.contains("09:12"), "older event was not collapsed");
        assert!(
            !screen.contains("second line"),
            "only the first body line is shown"
        );
    }

    #[test]
    fn the_body_gets_source_line_numbers_and_the_header_and_timeline_none() {
        let mut view = StoredTaskView::new(theme());
        view.attr(Attribute::Focus, AttrValue::Flag(true));
        view.open(task(), events());
        let (_, rows) = drawn(&mut view, 120, 40);
        let row_for = |rows: &[String], needle: &str| -> String {
            rows.iter()
                .find(|row| row.contains(needle))
                .unwrap_or_else(|| panic!("{needle} missing:\n{}", rows.join("\n")))
                .clone()
        };
        // The body's own source lines (task body, not the full task).
        for (needle, number) in [
            ("Plan", " 1 "),
            ("[x] one", " 3 "),
            ("Acceptance", " 9 "),
            ("[x] renders", "11 "),
            ("Notes", "14 "),
            ("A paragraph.", "16 "),
            ("^^^ operator remark", "18 "),
        ] {
            let row = row_for(&rows, needle);
            let gutter: String = row.chars().skip(2).take(3).collect();
            assert_eq!(gutter, number, "{needle}: {row:?}");
        }
        // Header, wait line and timeline carry no gutter: their text starts
        // at the pane's inner edge.
        for (needle, first) in [
            ("owner:", 'o'),
            ("in progress (verify)", 'i'),
            ("Timeline ·", 'T'),
        ] {
            let row = row_for(&rows, needle);
            assert_eq!(row.chars().nth(1), Some(first), "{needle}: {row:?}");
        }
        // `[tui] gutter = false` hides it from the body too.
        view.set_gutter(false);
        let (_, rows) = drawn(&mut view, 120, 40);
        let row = row_for(&rows, "[x] one");
        let gutter: String = row.chars().skip(2).take(3).collect();
        assert_ne!(gutter, " 3 ", "{row:?}");
    }

    #[test]
    fn exposes_checkbox_lines_cursor_block_and_version() {
        let mut view = StoredTaskView::new(theme());
        view.open(task(), events());
        assert_eq!(view.version(), 12);
        let checkboxes = view.checkboxes();
        assert_eq!(checkboxes.len(), 7);
        assert_eq!(
            checkboxes
                .iter()
                .map(|checkbox| (
                    checkbox.section.as_str(),
                    checkbox.index,
                    checkbox.line
                ))
                .collect::<Vec<_>>(),
            vec![
                ("Plan", 0, 3),
                ("Plan", 1, 4),
                ("Plan", 2, 5),
                ("Plan", 3, 6),
                ("Plan", 4, 7),
                ("Acceptance", 0, 11),
                ("Acceptance", 1, 12),
            ]
        );
        view.on(&key(Key::Down));
        assert_eq!(view.target(), Some((1, None)));
        assert_eq!(view.block_under_cursor().unwrap().md.lines, 3..=7);
        view.on(&key(Key::Char('>')));
        let selected = view.selected_checkbox().unwrap();
        assert_eq!(
            (selected.section.as_str(), selected.index, selected.line),
            ("Plan", 0, 3)
        );
        assert!(selected.checked);
        assert_eq!(view.body_doc().unwrap().lines[2], "- [x] one");
    }

    #[test]
    fn blocked_tasks_show_the_reason_without_a_stage() {
        let mut task = task();
        task.status = Status::Blocked;
        task.stage = None;
        task.blocked_reason = Some("waiting for api".into());
        let mut view = StoredTaskView::new(theme());
        view.open(task, Vec::new());
        let (_, rows) = drawn(&mut view, 100, 24);
        let screen = rows.join("\n");
        assert!(
            screen.contains("⊘ k7f3 · blocked · feature · p1 · v12"),
            "{screen}"
        );
        assert!(screen.contains("blocked: waiting for api"), "{screen}");
        assert!(screen.contains("Timeline · no events"), "{screen}");
    }

    #[test]
    fn a_asks_to_approve_and_uppercase_a_does_nothing() {
        let mut view = StoredTaskView::new(theme());
        view.open(task(), Vec::new());
        assert_eq!(view.on(&key(Key::Char('a'))), Some(Msg::ApproveTask));
        // The key that used to approve is a plain letter to the body now.
        assert_eq!(view.on(&key(Key::Char('A'))), None);
        assert_eq!(view.target(), Some((0, None)));
    }

    #[test]
    fn header_puts_the_creation_time_and_age_first() {
        let created = chrono::Local
            .with_ymd_and_hms(2026, 12, 16, 14, 5, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        let theme = theme();
        let mut task = task();
        task.created = created;
        let outline = md::outline(&task.body);
        for (elapsed_ms, age) in [
            (30_000, "just now"),
            (5 * 60_000, "5m ago"),
            (5 * 60 * 60_000, "5h ago"),
            (3 * 24 * 60 * 60_000, "3d ago"),
        ] {
            let header =
                header_lines(&task, &outline, &theme, created + elapsed_ms);
            let first = &header[0];
            assert_eq!(
                first.to_string(),
                format!("2026-12-16 14:05 · {age}  Stored task view")
            );
            assert_eq!(first.spans[0].style, theme.muted);
            assert_eq!(first.spans[2].style, theme.muted.dim());
            assert_eq!(first.spans[4].style, theme.heading);
        }
        // The first content row of the view begins with the creation time.
        let mut view = StoredTaskView::new(theme);
        view.open(task, Vec::new());
        view.set_now_ms(created + 3 * 24 * 60 * 60_000);
        let (_, rows) = drawn(&mut view, 120, 24);
        assert!(
            rows[1].contains("2026-12-16 14:05 · 3d ago  Stored task view"),
            "{rows:#?}"
        );
    }

    #[test]
    fn a_narrow_header_keeps_the_date_and_truncates_the_title() {
        let created = chrono::Local
            .with_ymd_and_hms(2026, 12, 16, 14, 5, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        let mut task = task();
        task.title = "A very long stored task title for a narrow pane".into();
        task.created = created;
        let mut view = StoredTaskView::new(theme());
        view.open(task, Vec::new());
        view.set_now_ms(created + 3 * 24 * 60 * 60_000);
        let (_, rows) = drawn(&mut view, 40, 24);
        let screen = rows.join("\n");
        assert!(
            screen.contains("2026-12-16 14:05 · 3d ago"),
            "the date and age stay:\n{screen}"
        );
        assert!(
            rows[1].contains("A very lon…"),
            "the title truncates:\n{rows:#?}"
        );
        assert!(
            !screen.contains("A very long stored task title for a narrow pane"),
            "the full title is not shown:\n{screen}"
        );
    }

    #[test]
    fn an_approved_draft_wears_the_mark_in_its_header() {
        let mut draft = task();
        draft.status = Status::Draft;
        draft.stage = None;
        let mut view = StoredTaskView::new(theme());
        view.open(draft.clone(), Vec::new());
        let (_, rows) = drawn(&mut view, 120, 24);
        let screen = rows.join("\n");
        assert!(
            screen.contains("? k7f3 · draft · feature · p1 · v12"),
            "{screen}"
        );
        assert!(screen.contains("waits for your approval (a)"), "{screen}");
        assert!(!screen.contains("approved"), "{screen}");

        // Approved: the icon of the list row changes; the words say it too.
        draft.approved = true;
        view.open(draft, Vec::new());
        let (buffer, rows) = drawn(&mut view, 120, 24);
        let screen = rows.join("\n");
        assert!(
            screen.contains("◉ k7f3 · draft · approved · feature · p1 · v12"),
            "{screen}"
        );
        assert!(screen.contains("approved: waits for the agent"), "{screen}");
        let row = rows
            .iter()
            .position(|row| row.contains("draft · approved"))
            .unwrap();
        assert_eq!(
            buffer[(1, row as u16)].fg,
            view.theme.checkbox_done.fg.unwrap()
        );

        // Past draft the status says it: only a draft wears the mark.
        let mut started = task();
        started.approved = true;
        view.open(started, Vec::new());
        let (_, rows) = drawn(&mut view, 120, 24);
        let screen = rows.join("\n");
        assert!(
            screen.contains("⊤ k7f3 · in-progress/verify · feature · p1 · v12"),
            "{screen}"
        );
        assert!(!screen.contains("approved"), "{screen}");
    }
}

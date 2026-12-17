//! Record the real TUI on a test terminal for the website player.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use ratatui::buffer::Cell as TerminalCell;
use ratatui::style::{Color, Modifier};
use specdev_api::task::{EventKind, ListQuery};

use super::{
    Buffer, DeserializeOwned, Harness, KeyCode, MemoryStore, Project, Serialize,
    Stage, Status, StoreClient, Task, TaskClient, TaskEvent, TaskList,
    browser_with_cached_tasks, fs, json, task_with,
};
use crate::tui::theme::ICONS;

const WIDTH: u16 = 100;
const HEIGHT: u16 = 28;
const TIME: i64 = 1_735_725_600_000;
const DRAFT: &str = "a101";
const UPLOADS: &str = "a102";
const ANSWER: &str = "Use exact tags. Free-text search still matches titles.";
const REVIEW_PLAN: &str = "## Summary

Help readers narrow search results without changing their query.

## Plan

- [ ] Add a tag filter to search.
- [ ] Keep selected filters in the URL.
- [ ] Show the active filters above results.

## Acceptance

- [ ] Combining a query and a tag narrows the results.

## Manual checks

- [ ] Reload a filtered search and check the selected tag.
";
const UPLOAD_PLAN: &str = "## Plan

- [x] Retry transient errors with a short backoff.
- [ ] Keep the original upload ID on retry.

## Manual checks

- [ ] Reconnect mid-upload.
- [ ] Cancel while waiting for a retry.

## Acceptance

- [ ] One upload is stored after reconnecting.
";

// Keep the other task rows on every refresh, while delegating writes and
// lookups for the featured task to the behavior harness's store.
#[derive(Clone)]
struct DemoStore {
    featured: MemoryStore,
    neighbors: Vec<Task>,
}

impl TaskClient for DemoStore {
    fn tasks(&self, query: &ListQuery) -> Result<TaskList, String> {
        let mut list = TaskClient::tasks(&self.featured, query)?;
        list.tasks.extend(self.neighbors.iter().cloned());
        Ok(list)
    }
}

impl crate::tui::app::MailClient for DemoStore {
    fn mail_get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        StoreClient::get(self, path)
    }
}

impl StoreClient for DemoStore {
    fn tasks(&self, query: &ListQuery) -> Result<TaskList, String> {
        TaskClient::tasks(self, query)
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        match self.neighbors.iter().find(|task| {
            path == specdev_api::routes::TASK.replace("{id}", &task.id)
                || path
                    == specdev_api::routes::TASK_EVENTS.replace("{id}", &task.id)
        }) {
            Some(task)
                if path == specdev_api::routes::TASK.replace("{id}", &task.id) =>
            {
                serde_json::from_value(json!({"task": task, "links": []}))
                    .map_err(|error| error.to_string())
            }
            Some(_) => serde_json::from_value(json!({"events": []}))
                .map_err(|error| error.to_string()),
            None => self.featured.get(path),
        }
    }

    fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, String> {
        let reply = self.featured.post(path, body)?;
        let mut state = self.featured.state.lock().unwrap();
        if path == specdev_api::routes::TASK_SET.replace("{id}", &state.task.id) {
            let request = serde_json::to_value(body).unwrap();
            let event = TaskEvent {
                id: format!("event-{}", state.events.len() + 1),
                task: state.task.id.clone(),
                at: state.task.updated,
                actor: "operator".into(),
                kind: EventKind::Set,
                body: String::new(),
                data: json!({"fields": ["body"], "intent": request["intent"]}),
            };
            state.events.push(event);
        }
        Ok(reply)
    }
}

fn fixtures() -> Vec<Task> {
    [
        (
            DRAFT,
            "add-search-filters",
            "Add search filters",
            Status::Draft,
            None,
            REVIEW_PLAN,
        ),
        (
            UPLOADS,
            "retry-uploads",
            "Retry interrupted uploads",
            Status::InProgress,
            Some(Stage::Implement),
            UPLOAD_PLAN,
        ),
        (
            "a103",
            "rate-limit-login",
            "Rate limit login",
            Status::Ready,
            None,
            "## Summary\n\nSlow repeated login attempts from the same client.\n",
        ),
        (
            "a104",
            "cache-api-responses",
            "Cache API responses",
            Status::Done,
            None,
            "## Summary\n\nCache public responses for one minute.\n",
        ),
    ]
    .into_iter()
    .map(|(id, slug, title, status, stage, body)| {
        let mut task = task_with(id, Some(slug), status, stage, TIME);
        task.project = "alpha".into();
        task.title = title.into();
        task.body = body.into();
        task.labels.clear();
        task.assignee = None;
        task.scope.clear();
        task.goal.clear();
        task.plan.clear();
        task.acceptance.clear();
        task.review.clear();
        task.summary.clear();
        task.created = TIME;
        task
    })
    .collect()
}

fn start(featured: &str) -> (Harness, DemoStore) {
    let project = Project::new(&[
        (
            "specs/ctx.md",
            "# Alpha\n\nImprove search and make uploads reliable on slow connections.\n",
        ),
        (
            "specs/overview.md",
            "# Overview\n\nAlpha helps readers find and share reference material.\n",
        ),
        (
            "specs/tracks/search.md",
            "# Search\n\nReaders can search by title. Tags will help narrow broad results.\n",
        ),
    ]);
    let tasks = fixtures();
    let browser = browser_with_cached_tasks(&project, tasks.clone());
    let store = DemoStore {
        featured: MemoryStore::new(
            tasks
                .iter()
                .find(|task| task.id == featured)
                .unwrap()
                .clone(),
        ),
        neighbors: tasks
            .into_iter()
            .filter(|task| task.id != featured)
            .collect(),
    };
    if featured == UPLOADS {
        store.featured.state.lock().unwrap().events = vec![
            TaskEvent {
                id: "event-1".into(),
                task: UPLOADS.into(),
                at: TIME - 120_000,
                actor: "agent".into(),
                kind: EventKind::Comment,
                body: "Retry uses the original upload ID.".into(),
                data: serde_json::Value::Null,
            },
            TaskEvent {
                id: "event-2".into(),
                task: UPLOADS.into(),
                at: TIME - 60_000,
                actor: "agent".into(),
                kind: EventKind::Set,
                body: String::new(),
                data: json!({"fields": ["body"], "intent": {"kind": "edit",
                    "sections": [{"name": "Plan", "added": 3, "removed": 1}]}}),
            },
        ];
    }
    let mut harness = Harness::start_with_store(project, browser, store.clone());
    harness.terminal.backend_mut().resize(WIDTH, HEIGHT);
    assert!(harness.refresh_tasks(&store));
    harness.settle_store();
    (harness, store)
}

enum Action {
    Key(KeyCode),
    Control(char),
    Type(&'static str),
    Answer,
}

use Action::{Answer, Control, Key, Type};
use KeyCode::{Char, Down, Enter, Right};

struct Step(&'static [Action], u32, &'static str, &'static str);

const REVIEW: &[Step] = &[
    Step(
        &[Key(Char('t')), Key(Down), Key(Down)],
        1500,
        "Open the search filters draft from the task list.",
        "Add search filters",
    ),
    Step(&[Key(Right)], 900, "Focus the task view.", "↑↓ block"),
    Step(
        &[Key(Down), Key(Down), Key(Down)],
        1100,
        "Move to the Plan checklist.",
        "Add a tag filter",
    ),
    Step(
        &[Key(Right)],
        1200,
        "Press → to select the first plan item.",
        "↑↓ item",
    ),
    Step(
        &[Key(Char('c'))],
        800,
        "Press c to compose a remark.",
        "comment on item",
    ),
    Step(
        &[Type("Should tags be exact matches?")],
        1400,
        "Ask how tags should match.",
        "Should tags be exact matches?",
    ),
    Step(
        &[Key(Enter)],
        1400,
        "Enter saves the remark under the item.",
        "Should tags be exact matches?",
    ),
    Step(
        &[Answer],
        2200,
        "The agent answers below the remark.",
        "Use exact tags. Free-text search still matches",
    ),
    Step(
        &[Key(Char('a'))],
        1600,
        "Press a: the popup says what approving does.",
        "Records your approval. The agent may then move it draft → ready and start the work.",
    ),
    Step(
        &[Key(Char('y'))],
        2300,
        "Press y to approve the draft.",
        "draft · approved",
    ),
];

const TICK: &[Step] = &[
    Step(
        &[Key(Char('t'))],
        1500,
        "Open an in-progress upload task.",
        "Retry interrupted uploads",
    ),
    Step(
        &[Key(Right), Key(Down), Key(Down), Key(Down)],
        1200,
        "Move to the Manual checks list.",
        "Manual checks",
    ),
    Step(
        &[Key(Right)],
        1300,
        "Select the reconnect check.",
        "↑↓ item",
    ),
    Step(
        &[Key(Char(' '))],
        2600,
        "Space ticks the check and records it in the timeline.",
        "operator ticked Manual checks 1 \"Reconnect",
    ),
];

const THEMES: &[Step] = &[
    Step(&[], 1200, "Start with the default theme.", "Search"),
    Step(
        &[Control('p')],
        1400,
        "Ctrl+P opens the command palette.",
        "Switch theme",
    ),
    Step(
        &[Key(Enter)],
        1200,
        "Choose Switch theme.",
        "default  (current)",
    ),
    Step(&[Key(Down)], 1300, "Preview Light.", "light"),
    Step(
        &[Key(Down)],
        1300,
        "Preview High Contrast.",
        "high-contrast",
    ),
    Step(&[Key(Down)], 1300, "Preview Calm.", "calm"),
    Step(
        &[Key(Enter)],
        2000,
        "Enter keeps the previewed theme.",
        "Search",
    ),
];

type Run = (String, String);

#[derive(Serialize)]
struct Frame {
    rows: Vec<Vec<Run>>,
    hold_ms: u32,
    caption: &'static str,
}

#[derive(Serialize)]
struct Story {
    width: u16,
    height: u16,
    frames: Vec<Frame>,
}

fn play(featured: &str, steps: &[Step]) -> Story {
    let (mut harness, store) = start(featured);
    let frames = steps
        .iter()
        .map(|Step(actions, hold_ms, caption, expected)| {
            for action in *actions {
                match *action {
                    Key(key) => harness.key(key),
                    Control(key) => harness.ctrl(key),
                    Type(text) => harness.type_text(text),
                    Answer => {
                        let mut task =
                            store.featured.state.lock().unwrap().task.clone();
                        let remark = "Should tags be exact matches?";
                        assert!(task.body.contains(remark));
                        task.body = task
                            .body
                            .replace(remark, &format!("{remark}\n  &&& {ANSWER}"));
                        task.version += 1;
                        task.updated += 1;
                        store.featured.replace(task);
                        assert!(harness.refresh_tasks(&store));
                    }
                }
                harness.settle_store();
            }
            let mut buffer = harness.draw();
            assert_eq!(buffer.area.width, WIDTH);
            assert_eq!(buffer.area.height, HEIGHT);
            normalize_track_title(&mut buffer);
            let rows = rows(&buffer);
            let screen = rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|(text, _)| text.as_str())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                screen.contains(expected),
                "{caption}\nExpected {expected:?}\n{screen}"
            );
            Frame {
                rows,
                hold_ms: *hold_ms,
                caption,
            }
        })
        .collect();
    Story {
        width: WIDTH,
        height: HEIGHT,
        frames,
    }
}

fn normalize_track_title(buffer: &mut Buffer) {
    // The file preview shows the absolute scratch path, which can also be
    // clipped by the pane. Replace that title and restore its border.
    let Some(corner) = (1..WIDTH - 2).find(|&x| {
        buffer[(x, 0)].symbol() == "┌"
            && buffer[(x + 1, 0)].symbol() == " "
            && buffer[(x + 2, 0)].symbol() == "/"
    }) else {
        return;
    };
    let title = " alpha/specs/tracks/search.md ";
    let title_style = buffer[(corner + 1, 0)].style();
    let border_style = buffer[(corner, 0)].style();
    let (end, _) =
        buffer.set_stringn(corner + 1, 0, title, title.len(), title_style);
    buffer.set_string(
        end,
        0,
        "─".repeat(usize::from(WIDTH - end - 1)),
        border_style,
    );
}

fn color_name(color: Color) -> String {
    match color {
        Color::DarkGray => "dark-gray".into(),
        Color::LightRed => "light-red".into(),
        Color::LightGreen => "light-green".into(),
        Color::LightYellow => "light-yellow".into(),
        Color::LightBlue => "light-blue".into(),
        Color::LightMagenta => "light-magenta".into(),
        Color::LightCyan => "light-cyan".into(),
        Color::Indexed(index) => format!("indexed-{index}"),
        color => color.to_string().to_ascii_lowercase(),
    }
}

fn style(cell: &TerminalCell) -> String {
    let mut tokens = Vec::new();
    for (prefix, color) in [("fg", cell.fg), ("bg", cell.bg)] {
        if color != Color::Reset {
            tokens.push(format!("{prefix}-{}", color_name(color)));
        }
    }
    for (modifier, token) in [
        (Modifier::BOLD, "b"),
        (Modifier::ITALIC, "i"),
        (Modifier::DIM, "d"),
        (Modifier::UNDERLINED, "u"),
        (Modifier::REVERSED, "r"),
    ] {
        if cell.modifier.contains(modifier) {
            tokens.push(token.into());
        }
    }
    tokens.join(" ")
}

fn rows(buffer: &Buffer) -> Vec<Vec<Run>> {
    (buffer.area.top()..buffer.area.bottom())
        .map(|y| {
            let mut runs: Vec<Run> = Vec::new();
            let mut covered = 0;
            for x in buffer.area.left()..buffer.area.right() {
                if covered > 0 {
                    covered -= 1;
                    continue;
                }
                let cell = &buffer[(x, y)];
                let symbol = cell.symbol();
                covered =
                    ratatui::text::Span::raw(symbol).width().saturating_sub(1);
                let style = style(cell);
                match runs.last_mut() {
                    Some((text, previous)) if *previous == style => {
                        text.push_str(symbol)
                    }
                    _ => runs.push((symbol.into(), style)),
                }
            }
            if let Some((text, style)) = runs.last_mut()
                && style.is_empty()
            {
                text.truncate(text.trim_end_matches(' ').len());
                if text.is_empty() {
                    runs.pop();
                }
            }
            runs
        })
        .collect()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn is_box_char(ch: char) -> bool {
    ('\u{2500}'..='\u{257F}').contains(&ch)
}

/// A symbol that may come from a fallback font on the site: the arrows, the
/// pointer, and the task icons (never the two that are plain ASCII, which
/// every font has). Each gets a cell of its own, one column wide, so a
/// wider or narrower glyph cannot move the grid.
fn is_cell_symbol(ch: char) -> bool {
    matches!(ch, '←' | '→' | '▶' | '▸')
        || ICONS
            .iter()
            .any(|icon| !icon.glyph.is_ascii() && icon.glyph.chars().eq([ch]))
}

fn split_run(text: &str, bold: bool) -> Vec<(String, &'static str)> {
    if !text.chars().any(is_cell_symbol) && !(bold && text.chars().any(is_box_char))
    {
        return vec![(text.to_string(), "")];
    }
    let mut parts: Vec<(String, &'static str)> = Vec::new();
    for ch in text.chars() {
        if is_cell_symbol(ch) {
            parts.push((ch.to_string(), "tui-cell"));
            continue;
        }
        let kind = if bold && is_box_char(ch) {
            "tui-box"
        } else {
            ""
        };
        if let Some((prev, prev_kind)) = parts.last_mut()
            && *prev_kind == kind
            && kind != "tui-cell"
        {
            prev.push(ch);
        } else {
            parts.push((ch.to_string(), kind));
        }
    }
    parts
}

fn html(frame: &Frame, width: u16) -> String {
    let mut output = format!(
        "<pre class=\"tui\" style=\"--cols:{width}\" aria-label=\"specdev tui: {}\"><span class=\"tui-grid\">",
        escape(frame.caption)
    );
    for (index, row) in frame.rows.iter().enumerate() {
        if index > 0 {
            output.push('\n');
        }
        output.push_str("<span class=\"tui-row\">");
        for (text, style) in row {
            let bold = style.split_whitespace().any(|token| token == "b");
            for (chunk, extra) in split_run(text, bold) {
                let mut classes = Vec::new();
                let mut css = String::new();
                for token in style.split_whitespace() {
                    if let Some(hex) = token.strip_prefix("fg-#") {
                        write!(css, "--tui-fg:#{hex};").unwrap();
                    } else if let Some(hex) = token.strip_prefix("bg-#") {
                        write!(css, "--tui-bg:#{hex};").unwrap();
                    } else if !(token == "b" && extra == "tui-box") {
                        classes.push(token);
                    }
                }
                if !extra.is_empty() {
                    classes.push(extra);
                }
                write!(output, "<span class=\"{}\"", classes.join(" ")).unwrap();
                if !css.is_empty() {
                    write!(output, " style=\"{css}\"").unwrap();
                }
                write!(output, ">{}</span>", escape(&chunk)).unwrap();
            }
        }
        output.push_str("</span>");
    }
    output.push_str("</span></pre>\n");
    output
}

fn write_story(out: &Path, name: &str, story: &Story) {
    let demos = out.join("static/demos");
    let partials = out.join("templates/partials");
    fs::create_dir_all(&demos).unwrap();
    fs::create_dir_all(&partials).unwrap();
    let mut json = serde_json::to_vec(story).unwrap();
    json.push(b'\n');
    fs::write(demos.join(format!("tui-{name}.json")), json).unwrap();
    fs::write(
        partials.join(format!("tui-{name}.html")),
        html(&story.frames[0], story.width),
    )
    .unwrap();
}

#[test]
#[ignore]
fn export_site_frames() {
    let out = std::env::var_os("SPECDEV_SITE_OUT").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("website"),
        PathBuf::from,
    );
    for (name, featured, steps) in [
        ("review", DRAFT, REVIEW),
        ("tick", UPLOADS, TICK),
        ("themes", DRAFT, THEMES),
    ] {
        write_story(&out, name, &play(featured, steps));
    }
}

#[test]
fn groups_styled_cells_and_escapes_the_static_frame() {
    use ratatui::layout::Rect;
    use ratatui::style::Style;

    let mut buffer = Buffer::empty(Rect::new(0, 0, 7, 2));
    let style = Style::default()
        .fg(Color::Rgb(1, 2, 255))
        .bg(Color::LightCyan)
        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
    buffer.set_string(0, 0, "<& ", style);
    buffer.set_string(3, 0, "界", Style::default());
    let frame = Frame {
        rows: rows(&buffer),
        hold_ms: 1200,
        caption: "A \"sample\"",
    };
    assert_eq!(
        serde_json::to_value(&frame).unwrap(),
        json!({
            "rows": [[["<& ", "fg-#0102ff bg-light-cyan b u"], ["界", ""]], []],
            "hold_ms": 1200, "caption": "A \"sample\""
        })
    );
    assert_eq!(
        html(&frame, buffer.area.width),
        concat!(
            "<pre class=\"tui\" style=\"--cols:7\" aria-label=\"specdev tui: A &quot;sample&quot;\"><span class=\"tui-grid\">",
            "<span class=\"tui-row\">",
            "<span class=\"bg-light-cyan b u\" style=\"--tui-fg:#0102ff;\">&lt;&amp; </span>",
            "<span class=\"\">界</span></span>\n",
            "<span class=\"tui-row\"></span></span></pre>\n"
        )
    );
}

#[test]
fn splits_bold_box_drawing_and_pins_fallback_symbols() {
    let frame = Frame {
        rows: vec![
            vec![("── tracks".into(), "fg-#ffd75f b".into())],
            vec![("▶ ◉".into(), "fg-#000000 bg-#ffd75f b".into())],
            vec![("┏━┓".into(), "fg-#ffd75f b".into())],
        ],
        hold_ms: 1000,
        caption: "demo",
    };
    assert_eq!(
        html(&frame, 9),
        concat!(
            "<pre class=\"tui\" style=\"--cols:9\" aria-label=\"specdev tui: demo\"><span class=\"tui-grid\">",
            "<span class=\"tui-row\">",
            "<span class=\"tui-box\" style=\"--tui-fg:#ffd75f;\">──</span>",
            "<span class=\"b\" style=\"--tui-fg:#ffd75f;\"> tracks</span></span>\n",
            "<span class=\"tui-row\">",
            "<span class=\"b tui-cell\" style=\"--tui-fg:#000000;--tui-bg:#ffd75f;\">▶</span>",
            "<span class=\"b\" style=\"--tui-fg:#000000;--tui-bg:#ffd75f;\"> </span>",
            "<span class=\"b tui-cell\" style=\"--tui-fg:#000000;--tui-bg:#ffd75f;\">◉</span></span>\n",
            "<span class=\"tui-row\">",
            "<span class=\"tui-box\" style=\"--tui-fg:#ffd75f;\">┏━┓</span></span>",
            "</span></pre>\n"
        )
    );
}

#[test]
fn task_rows_pin_their_icons_into_single_cells() {
    // Every icon that isn't ASCII gets a cell of its own; the ASCII ones
    // ride along in the run, like any other text.
    for icon in ICONS {
        let ch = icon.glyph.chars().next().unwrap();
        assert_eq!(
            is_cell_symbol(ch),
            !icon.glyph.is_ascii(),
            "{}",
            icon.legend
        );
    }
}

#[test]
fn review_story_opens_on_the_draft_task() {
    let story = play(DRAFT, REVIEW);
    let text = |frame: &Frame| -> String {
        frame
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|(text, _)| text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let first = text(&story.frames[0]);
    assert!(first.contains("Add search filters"));
    assert!(first.contains("waits for your approval"));
    assert!(first.contains("── tasks"));
    // Approving shows in the popup, then in the notice and the header.
    let prompt = text(&story.frames[story.frames.len() - 2]);
    assert!(prompt.contains(" approve draft "), "{prompt}");
    assert!(prompt.contains("Approve a101?"), "{prompt}");
    let last = text(&story.frames[story.frames.len() - 1]);
    assert!(
        last.contains("a101 approved: the agent can now start it"),
        "{last}"
    );
    assert!(last.contains("waits for the agent"), "{last}");
}

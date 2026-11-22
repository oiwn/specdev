//! Drawing: browser pane, document view, composer, notice bar, help.
//! Pure functions over `App` state, so `TestBackend` tests cover them
//! without a terminal.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Clear, List, ListItem, ListState, Padding, Paragraph, Widget,
};

use crate::md::{DocKind, InlineSpan, Marker};
use crate::task::Status;

use super::browser::Group;
use super::doc::remark_text;
use super::{App, Focus, Pending, short};

pub fn draw(f: &mut Frame, app: &App) {
    let [main, notice_area] =
        Layout::vertical([Constraint::Min(4), Constraint::Length(1)])
            .areas(f.area());

    let [browser_area, doc_area] = Layout::horizontal([
        Constraint::Length(browser_width(app, main.width)),
        Constraint::Min(20),
    ])
    .areas(main);

    draw_browser(f, browser_area, app);
    draw_doc(f, doc_area, app);
    draw_notice(f, notice_area, app);
    if let Some(composer) = &app.composer {
        draw_composer(f, f.area(), composer, app);
    }
    draw_confirm(f, f.area(), app);
    if app.help {
        draw_help(f, f.area());
    }
}

/// Wide enough for the longest visible row, never more than a quarter of
/// the screen: the document is what's being read.
fn browser_width(app: &App, total: u16) -> u16 {
    let longest = app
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
    let want = (longest + 5) as u16;
    want.clamp(18, (total / 4).max(18))
}

fn group_header(app: &App, group: Group) -> String {
    if group != Group::Done {
        return format!("── {} ", group.title());
    }
    let count = app
        .browser
        .entries
        .iter()
        .filter(|e| e.group == Group::Done)
        .count();
    let fold = if app.show_done { "▾" } else { "▸ d" };
    format!("── done ({count}) {fold} ")
}

fn draw_browser(f: &mut Frame, area: Rect, app: &App) {
    let theme = &app.theme;
    let focused = app.focus == Focus::Browser;
    let mut items: Vec<ListItem> = Vec::new();
    // Spacer rows shift display rows away from `app.items` indices.
    let mut selected_row = None;
    let mut last_group: Option<Group> = None;
    for (i, item) in app.items.iter().enumerate() {
        match &item.entry {
            None => {
                if last_group.is_some() {
                    items.push(ListItem::new(""));
                }
                items.push(ListItem::new(Line::styled(
                    group_header(app, item.group),
                    theme.heading,
                )));
                last_group = Some(item.group);
            }
            Some(entry) => {
                let selected = i == app.browser_sel;
                if selected {
                    selected_row = Some(items.len());
                }
                let pointer = if selected { "▶ " } else { "  " };
                let mut line = vec![Span::raw(pointer)];
                line.push(Span::raw(entry.label.clone()));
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
                items.push(ListItem::new(Line::from(line).style(style)));
            }
        }
    }
    let mut state = ListState::default();
    state.select(selected_row);
    let block = pane_block(" files ", focused, theme);
    let (_, view_rows) = app.page.get();
    app.page.set((block.inner(area).height, view_rows));
    let list = List::new(items).block(block).highlight_style(if focused {
        theme.selection_bar
    } else {
        theme.selection
    });
    f.render_stateful_widget(list, area, &mut state);
}

/// Pane frame: the focused pane gets a thick accent border and a bold title.
fn pane_block<'a>(
    title: impl Into<Line<'a>>,
    focused: bool,
    theme: &crate::tui::Theme,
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

fn status_style(theme: &crate::tui::Theme, status: &str) -> Style {
    match status.split('/').next().and_then(|s| s.parse().ok()) {
        Some(Status::InProgress) => theme.checkbox_open,
        Some(Status::Approval) => theme.answer,
        Some(Status::Ready) => theme.code,
        Some(Status::Blocked) => theme.remark,
        _ => theme.muted,
    }
}

fn draw_doc(f: &mut Frame, area: Rect, app: &App) {
    let theme = &app.theme;
    let focused = app.focus == Focus::Doc;
    let Some(doc) = &app.doc else {
        let block = pane_block(" view ", focused, theme);
        let inner = block.inner(area);
        f.render_widget(block, area);
        f.render_widget(
            Paragraph::new("select a file in the files pane").style(theme.muted),
            inner,
        );
        return;
    };
    let title = format!(
        " {}{} ",
        doc.path.display(),
        if doc.kind == crate::tui::doc::FileKind::DoneTask {
            " — read-only"
        } else {
            ""
        }
    );
    let block = pane_block(title, focused, theme);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.width < 4 || inner.height == 0 {
        return;
    }

    // Soft wrapping makes heights depend on the width, so the whole document
    // is laid out on a canvas first and the window is copied out of it —
    // a block half scrolled off the top still clips cleanly.
    let views: Vec<BlockView> = (0..doc.blocks.len())
        .map(|i| block_view(app, doc, i, inner.width))
        .collect();
    let total: u16 = views.iter().map(|v| v.height() + 1).sum(); // +1 spacing
    let mut canvas = Buffer::empty(Rect::new(0, 0, inner.width, total.max(1)));
    let mut top = 0u16;
    let mut focus = (0u16, 0u16);
    let mut tops = Vec::with_capacity(views.len());
    for (i, view) in views.iter().enumerate() {
        tops.push(top);
        let area = Rect::new(0, top, inner.width, view.height());
        let picked = draw_view(&mut canvas, area, &app.theme, view);
        if i == app.doc_sel {
            // In item mode, follow the item, not the whole list.
            focus = picked.unwrap_or((top, top + view.height().saturating_sub(1)));
        }
        top += view.height() + 1;
    }
    // Scroll only when the selection would leave the window.
    let height = inner.height;
    let (files_rows, _) = app.page.get();
    app.page.set((files_rows, height));
    *app.block_tops.borrow_mut() = tops;
    let mut scroll = app.scroll.get().min(total.saturating_sub(height));
    if focus.1 >= scroll + height {
        scroll = focus.1 + 1 - height;
    }
    if focus.0 < scroll {
        scroll = focus.0;
    }
    app.scroll.set(scroll);
    let buf = f.buffer_mut();
    for y in 0..height.min(total.saturating_sub(scroll)) {
        for x in 0..inner.width {
            buf[(inner.x + x, inner.y + y)] = canvas[(x, scroll + y)].clone();
        }
    }
}

/// How a block is framed in the view.
#[derive(Clone, Copy)]
enum Border {
    None,
    /// `^^^`/`&&&` box in the marker's color.
    Marker(Style),
    /// The cursor: thick border in the selection color.
    Selected,
    /// A list in item mode: thin frame, the item carries the cursor.
    ListContext,
}

/// One block laid out at the pane width.
struct BlockView {
    lines: Vec<Line<'static>>,
    border: Border,
    /// Lists sit one column further in, leaving room for the item border.
    list: bool,
    /// Item mode: the picked item's row range in `lines`.
    picked: Option<std::ops::Range<usize>>,
}

impl BlockView {
    fn height(&self) -> u16 {
        let frame = if matches!(self.border, Border::None) {
            0
        } else {
            2
        };
        let item = if self.picked.is_some() { 2 } else { 0 };
        self.lines.len() as u16 + frame + item
    }
}

/// Content always sits one column in from each side, where a border goes:
/// selecting a block frames it without reflowing its text.
fn block_view(
    app: &App,
    doc: &crate::tui::doc::Doc,
    index: usize,
    pane_width: u16,
) -> BlockView {
    let theme = &app.theme;
    let selected = app.focus == Focus::Doc && index == app.doc_sel;
    let vb = &doc.blocks[index];
    let width = pane_width.saturating_sub(2) as usize;
    let src = |n: usize| doc.lines.get(n - 1).cloned().unwrap_or_default();
    let wrapped = |style: Style, hang: usize| -> Vec<Line<'static>> {
        vb.md
            .lines
            .clone()
            .flat_map(|n| wrap(vec![Span::styled(src(n), style)], width, hang))
            .collect()
    };
    let plain = if selected {
        Border::Selected
    } else {
        Border::None
    };
    let view = |lines, border| BlockView {
        lines,
        border,
        list: false,
        picked: None,
    };
    match &vb.md.kind {
        DocKind::FrontMatter => view(wrapped(theme.frontmatter, 2), plain),
        DocKind::Heading { level } => {
            let indent = "  ".repeat(level.saturating_sub(1) as usize);
            let hang = indent.len();
            let mut spans = vec![Span::raw(indent)];
            spans.extend(styled(&vb.md.inlines, theme.heading, theme));
            view(wrap(spans, width, hang), plain)
        }
        DocKind::Paragraph { marker: None } => {
            let spans = styled(&vb.md.inlines, Style::new(), theme);
            view(wrap(spans, width, 0), plain)
        }
        DocKind::Paragraph {
            marker: Some(marker),
        } => {
            let style = match marker {
                Marker::Answer => theme.answer,
                Marker::Remark => theme.remark,
            };
            let border = if selected {
                Border::Selected
            } else {
                Border::Marker(style)
            };
            view(wrapped(style, 4), border)
        }
        DocKind::List { items } => {
            let width = width.saturating_sub(2);
            let picked = if selected { app.item_sel } else { None };
            let mut lines = Vec::new();
            let mut range = None;
            for (n, item) in items.iter().enumerate() {
                // Blank lines between bullets in the source stay visible.
                if n > 0 && src(item.line - 1).trim().is_empty() {
                    lines.push(Line::default());
                }
                let start = lines.len();
                let (glyph, style) = match (item.checked, item.number) {
                    (Some(true), _) => ("[x] ".to_string(), theme.checkbox_done),
                    (Some(false), _) => ("[ ] ".to_string(), theme.checkbox_open),
                    (None, Some(number)) => (format!("{number}. "), theme.muted),
                    (None, None) => ("- ".to_string(), Style::new()),
                };
                let indent = "  ".repeat(item.depth);
                let hang = indent.len() + glyph.len();
                let mut spans =
                    vec![Span::raw(indent.clone()), Span::styled(glyph, style)];
                spans.extend(styled(&item.inlines, Style::new(), theme));
                lines.extend(wrap(spans, width, hang));
                for (line, marker) in &item.markers {
                    let style = match marker {
                        Marker::Answer => theme.answer,
                        Marker::Remark => theme.remark,
                    };
                    let text = format!("{indent}    {}", src(*line).trim());
                    let hang = indent.len() + 8;
                    lines.extend(wrap(
                        vec![Span::styled(text, style)],
                        width,
                        hang,
                    ));
                }
                if picked == Some(n) {
                    range = Some(start..lines.len());
                }
            }
            let border = match (range.is_some(), selected) {
                (true, _) => Border::ListContext,
                (false, true) => Border::Selected,
                _ => Border::None,
            };
            BlockView {
                lines,
                border,
                list: true,
                picked: range,
            }
        }
        // Code and tables keep their layout: clipped, not wrapped.
        _ => {
            let style = match vb.md.kind {
                DocKind::CodeBlock => theme.code,
                _ => theme.muted,
            };
            let lines = vb
                .md
                .lines
                .clone()
                .map(|n| Line::styled(src(n), style))
                .collect();
            view(lines, plain)
        }
    }
}

/// Inline text as styled spans over `base`: the Markdown syntax is already
/// gone, its meaning is carried by the style.
fn styled(
    inlines: &[InlineSpan],
    base: Style,
    theme: &crate::tui::Theme,
) -> Vec<Span<'static>> {
    inlines
        .iter()
        .map(|inline| {
            let mut style = if inline.code {
                base.patch(theme.code)
            } else {
                base
            };
            if inline.strong {
                style = style.bold();
            }
            if inline.emph {
                style = style.italic();
            }
            if inline.link {
                style = style.underlined();
            }
            Span::styled(inline.text.clone(), style)
        })
        .collect()
}

/// Draw a laid-out block into `area`; returns the picked item's rows (top,
/// bottom) in item mode, for scrolling.
fn draw_view(
    buf: &mut Buffer,
    area: Rect,
    theme: &crate::tui::Theme,
    view: &BlockView,
) -> Option<(u16, u16)> {
    let cursor = || {
        Block::bordered()
            .border_type(BorderType::Thick)
            .border_style(theme.selection)
    };
    let frame = match view.border {
        Border::None => None,
        Border::Marker(style) => Some(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(style),
        ),
        Border::Selected => Some(cursor()),
        Border::ListContext => Some(Block::bordered().border_style(theme.border)),
    };
    let mut y = area.y;
    if let Some(frame) = frame {
        frame.render(area, buf);
        y += 1;
    }
    let indent = if view.list { 2 } else { 1 };
    let x = area.x + indent;
    let width = area.width.saturating_sub(indent * 2);
    let mut picked = None;
    for (n, line) in view.lines.iter().enumerate() {
        if let Some(range) = &view.picked
            && range.start == n
        {
            let rect = Rect::new(x - 1, y, width + 2, range.len() as u16 + 2);
            cursor().render(rect, buf);
            picked = Some((rect.y, rect.bottom() - 1));
            y += 1;
        }
        line.render(Rect::new(x, y, width, 1), buf);
        y += 1;
        if view.picked.as_ref().is_some_and(|r| r.end == n + 1) {
            y += 1;
        }
    }
    picked
}

/// Word-wrap styled spans to `width` columns. Continuation rows start with
/// `hang` spaces (under the text, past a bullet or marker); a word longer
/// than a row is split by character.
fn wrap(
    spans: Vec<Span<'static>>,
    width: usize,
    hang: usize,
) -> Vec<Line<'static>> {
    let width = width.max(1);
    let hang = if hang * 2 > width { 0 } else { hang };
    let cols = |s: &str| Span::raw(s.to_string()).width();
    let mut rows: Vec<Vec<Span<'static>>> = vec![Vec::new()];
    let mut used = 0;
    let mut row_start = 0;
    let new_row = |rows: &mut Vec<Vec<Span<'static>>>| {
        rows.push(vec![Span::raw(" ".repeat(hang))]);
    };
    for span in spans {
        let style = span.style;
        for word in span.content.split_inclusive(' ') {
            let bare = cols(word.trim_end_matches(' '));
            if used > row_start && used + bare > width {
                new_row(&mut rows);
                (used, row_start) = (hang, hang);
            }
            if used + bare > width {
                for c in word.chars() {
                    let cw = cols(&c.to_string());
                    if used > row_start && used + cw > width {
                        new_row(&mut rows);
                        (used, row_start) = (hang, hang);
                    }
                    rows.last_mut()
                        .unwrap()
                        .push(Span::styled(c.to_string(), style));
                    used += cw;
                }
            } else {
                rows.last_mut()
                    .unwrap()
                    .push(Span::styled(word.to_string(), style));
                used += cols(word);
            }
        }
    }
    rows.into_iter().map(Line::from).collect()
}

fn draw_composer(f: &mut Frame, area: Rect, composer: &super::Composer, app: &App) {
    let theme = &app.theme;
    // Centered, compact, tall enough to read what you write: the quote on
    // top (up to 3 rows), then a wrapping input area.
    const QUOTE_ROWS: usize = 4;
    const INPUT_ROWS: usize = 8;
    let width = area.width.saturating_sub(4).min(80);
    let height = (QUOTE_ROWS + INPUT_ROWS + 3) as u16; // + rule + borders
    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height: height.min(area.height),
    };
    let (target, hint) = match (&composer.edit, composer.item) {
        (Some(_), _) => (" edit remark ", " Enter saves · Esc keeps draft "),
        (None, Some(_)) => {
            (" comment on item ", " Enter adds ^^^ · Esc keeps draft ")
        }
        (None, None) => (" comment ", " Enter adds ^^^ · Esc keeps draft "),
    };
    let block = Block::bordered()
        .border_type(BorderType::Thick)
        .border_style(theme.dialog)
        .padding(Padding::horizontal(1))
        .title(target)
        .title_style(theme.dialog.bold())
        .title_bottom(Line::styled(hint, theme.muted));
    let inner = block.inner(popup);
    f.render_widget(Clear, popup);
    f.render_widget(block, popup);
    let w = inner.width.saturating_sub(2) as usize; // "> " / "  " gutter
    if inner.height < 3 || w < 4 {
        return;
    }

    let mut quote = wrap_chars(&composer.quote, w);
    if quote.len() > QUOTE_ROWS {
        quote.truncate(QUOTE_ROWS);
        let last = &mut quote[QUOTE_ROWS - 1];
        *last = truncate(&format!("{last}…"), w);
    }
    let quote_rows = quote.len() as u16;
    let quote_lines: Vec<Line> = quote
        .into_iter()
        .map(|row| Line::styled(format!("│ {row}"), theme.muted))
        .collect();
    f.render_widget(
        Paragraph::new(quote_lines),
        Rect {
            height: quote_rows,
            ..inner
        },
    );
    f.render_widget(
        Paragraph::new(Line::styled(
            "─".repeat(inner.width as usize),
            theme.border,
        )),
        Rect {
            y: inner.y + quote_rows,
            height: 1,
            ..inner
        },
    );

    // Input: hard-wrapped at the width so the cursor maps to a cell; scroll
    // to keep the cursor row visible.
    let input_area = Rect {
        y: inner.y + quote_rows + 1,
        height: inner.height.saturating_sub(quote_rows + 1),
        ..inner
    };
    let text = composer.input.text();
    let rows = wrap_chars(&text, w);
    let cursor = composer.input.cursor();
    let (cur_row, cur_col) = (cursor / w, cursor % w);
    let visible = input_area.height as usize;
    let first = (cur_row + 1).saturating_sub(visible);
    let lines: Vec<Line> = rows
        .iter()
        .enumerate()
        .skip(first)
        .take(visible)
        .map(|(n, row)| {
            let gutter = if n == 0 { "› " } else { "  " };
            Line::from(vec![
                Span::styled(gutter, theme.remark),
                Span::styled(row.clone(), theme.dialog),
            ])
        })
        .collect();
    f.render_widget(Paragraph::new(lines), input_area);
    f.set_cursor_position((
        input_area.x + 2 + cur_col as u16,
        input_area.y + (cur_row - first) as u16,
    ));
}

/// Split into rows of exactly `width` chars (the last may be shorter); an
/// empty text is one empty row.
fn wrap_chars(text: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars
        .chunks(width.max(1))
        .map(|c| c.iter().collect())
        .collect()
}

fn draw_notice(f: &mut Frame, area: Rect, app: &App) {
    let theme = &app.theme;
    let hint = match (&app.composer, &app.confirm) {
        (Some(c), _) if c.edit.is_some() => "Enter save · Esc keeps the draft",
        (Some(_), _) => "Enter add · Esc keeps the draft",
        (None, Some(Pending::Delete(..))) => "y delete · n or Esc keeps it",
        (None, Some(Pending::Quit)) => "y quit · n or Esc stays",
        (None, None) => match app.focus {
            Focus::Browser => {
                "↑↓ file · PgUp/PgDn page · → view · [ ] group · r/t/s · d done · q quit · ? help"
            }
            Focus::Doc if app.item_sel.is_some() => {
                "↑↓ item · c comment item · e edit · d delete remark · ← or Esc leave list · q quit"
            }
            Focus::Doc => {
                "↑↓ block · PgUp/PgDn page · → list items · ← files · c comment · e edit · d delete remark · q quit"
            }
        },
    };
    let line = if app.notice.is_empty() {
        Line::styled(hint, theme.muted)
    } else {
        Line::from(vec![
            Span::styled(&*app.notice, theme.heading),
            Span::styled(format!("  — {hint}"), theme.muted),
        ])
    };
    f.render_widget(Paragraph::new(line), area);
}

/// A pending confirmation, drawn over everything else: the notice bar's
/// hint is easy to miss, the same box serves quit and delete, and only `y`,
/// `n` and Esc answer it.
fn draw_confirm(f: &mut Frame, area: Rect, app: &App) {
    let Some(pending) = &app.confirm else { return };
    let theme = &app.theme;
    let (title, question) = match pending {
        Pending::Quit => (" quit ", "Quit specdev tui?".to_string()),
        Pending::Delete(_, original) => (
            " delete remark ",
            format!("Delete \"^^^ {}\"?", short(remark_text(original))),
        ),
    };
    let popup = centered(area, 40, 5);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme.dialog)
        .padding(Padding::horizontal(1))
        .title(title)
        .title_style(theme.dialog.bold());
    let inner = block.inner(popup);
    f.render_widget(Clear, popup);
    f.render_widget(block, popup);
    let key = |ch: &str, label: &str, style: Style| {
        [
            Span::styled(ch.to_string(), style.bold()),
            Span::styled(label.to_string(), style),
        ]
    };
    let mut keys = Vec::new();
    keys.extend(key("y", " yes", theme.checkbox_done));
    keys.push(Span::raw("   "));
    keys.extend(key("n", " no", theme.remark));
    keys.push(Span::raw("   "));
    keys.push(Span::styled("esc cancel", theme.muted));
    let text = vec![
        Line::styled(question, theme.heading),
        Line::raw(""),
        Line::from(keys),
    ];
    f.render_widget(Paragraph::new(text).alignment(Alignment::Center), inner);
}

fn draw_help(f: &mut Frame, area: Rect) {
    let popup = centered(area, area.width * 60 / 100, 24);
    let text = vec![
        Line::raw(""),
        Line::styled("specdev tui", Style::new().bold()),
        Line::raw(""),
        Line::raw("  Tab        switch files / view pane"),
        Line::raw("  ↑↓ or j/k  move (files: entry, view: block or item)"),
        Line::raw("  PgUp/PgDn  page the files or the view"),
        Line::raw("  → or l     files → view → list items (> also steps in)"),
        Line::raw("  ← or h     list items → view → files (< also steps out)"),
        Line::raw("  [ / ]      previous / next group of files"),
        Line::raw("  Enter/g    focus view (files) · comment (view)"),
        Line::raw("  c          comment (reopens an open remark)"),
        Line::raw("  e          edit the ^^^ remark of the block or item"),
        Line::raw("  d          files: fold done · view: delete a remark"),
        Line::raw("  r / t / s  jump to tracks / tasks / specs"),
        Line::raw("  Esc        keep draft · leave list · back to files · quit"),
        Line::raw("  q          quit: asks y / n (Ctrl-C quits at once)"),
        Line::raw(""),
        Line::raw("  moving the files cursor previews the file at once;"),
        Line::raw("  comment drafts survive Esc and reopen on the same target."),
        Line::raw(""),
        Line::styled("any key closes this help", Style::new().dim()),
    ];
    let block = Block::bordered()
        .border_type(BorderType::Thick)
        .title(" help ");
    f.render_widget(Clear, popup);
    f.render_widget(Paragraph::new(text).block(block), popup);
}

/// A centered box of a fixed width and height, clipped to `area`.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width: w,
        height: height.min(area.height),
    }
}

fn truncate(text: &str, width: usize) -> String {
    let mut out: String = text.chars().take(width.saturating_sub(1)).collect();
    if text.chars().count() > width.saturating_sub(1) {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Palette;
    use crate::tui::browser::{Browser, Entry, Group};
    use crate::tui::doc::Doc;
    use crate::tui::input::Input;
    use crate::tui::theme::Theme;
    use crate::tui::{Composer, Focus, Pending};
    use ratatui::backend::TestBackend;

    fn app_with(doc: Doc) -> App {
        App {
            root: std::path::PathBuf::from("."),
            theme: Theme::resolve(&Palette::default()).unwrap(),
            browser: Browser::with_entries(vec![Entry {
                path: doc.path.clone(),
                label: "ctx".to_string(),
                group: Group::Specs,
                status: None,
                read_only: false,
            }]),
            items: Vec::new(),
            browser_sel: 0,
            doc: Some(doc),
            doc_sel: 0,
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

    #[test]
    fn renders_blocks_and_marker_box() {
        let doc = Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            "# Current Task Context: x\n\na paragraph\n\n^^^ remark here\n&&& answer here\n",
        )
        .unwrap();
        let app = app_with(doc);
        let mut term = ratatui::Terminal::new(TestBackend::new(60, 20)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let buffer = term.backend().buffer();
        let plain: String = buffer
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<Vec<_>>()
            .join("");
        assert!(plain.contains("Current Task Context: x"), "heading missing");
        assert!(plain.contains("a paragraph"));
        assert!(plain.contains("^^^ remark here"));
        assert!(plain.contains("&&& answer here"));
        // The remark got a box: border corners exist somewhere on its rows.
        assert!(plain.contains('┌') || plain.contains('│'));
    }

    #[test]
    fn browser_bar_lands_on_the_selected_file() {
        let doc =
            Doc::from_content(std::path::Path::new("specs/ctx.md"), "x\n").unwrap();
        let mut app = app_with(doc);
        let file = |label: &str, group| Entry {
            path: std::path::PathBuf::from(format!("{label}.md")),
            label: label.to_string(),
            group,
            status: None,
            read_only: false,
        };
        app.browser = Browser::with_entries(vec![
            file("ctx", Group::Specs),
            file("alpha", Group::Tracks),
        ]);
        app.items = app.browser.flat(false);
        app.browser_sel = 3; // header, ctx, header, alpha
        app.focus = Focus::Browser;
        let mut term = ratatui::Terminal::new(TestBackend::new(60, 12)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let buffer = term.backend().buffer();
        let bar = app.theme.selection_bar.bg;
        let row = (0..buffer.area.height)
            .find(|&y| buffer[(1, y)].bg == bar.unwrap())
            .expect("a highlighted row");
        let text: String = (1..18).map(|x| buffer[(x, row)].symbol()).collect();
        assert!(text.contains("alpha"), "bar on `{text}`");
    }

    #[test]
    fn composer_shows_quote_and_text() {
        let doc = Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            "# Current Task Context: x\n\na paragraph\n",
        )
        .unwrap();
        let mut app = app_with(doc);
        app.doc_sel = 1;
        let mut input = Input::default();
        for c in "check this".chars() {
            input.handle(ratatui::crossterm::event::KeyEvent::new(
                ratatui::crossterm::event::KeyCode::Char(c),
                ratatui::crossterm::event::KeyModifiers::NONE,
            ));
        }
        app.composer = Some(Composer {
            block: 1,
            item: None,
            span: 3..=3,
            quote: "a paragraph".to_string(),
            input,
            edit: None,
        });
        let mut term = ratatui::Terminal::new(TestBackend::new(60, 20)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let plain: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<Vec<_>>()
            .join("");
        assert!(plain.contains("a paragraph"), "quote missing");
        assert!(plain.contains("check this"), "input missing");
        assert!(plain.contains("Esc keeps draft"));
    }

    #[test]
    fn composer_is_wide_and_padded_inside_its_border() {
        let doc = Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            "# Current Task Context: x\n\na paragraph\n",
        )
        .unwrap();
        let mut app = app_with(doc);
        app.composer = Some(Composer {
            block: 1,
            item: None,
            span: 3..=3,
            quote: "a paragraph".to_string(),
            input: Input::with_text(&"x".repeat(300)),
            edit: Some((3, "^^^ old".to_string())),
        });
        let mut term = ratatui::Terminal::new(TestBackend::new(120, 30)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let buffer = term.backend().buffer();
        let rows: Vec<Vec<&str>> = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect()
            })
            .collect();
        let row = rows
            .iter()
            .find(|r| r.concat().contains("› x"))
            .expect("an input row");
        // The view pane's frame is thick too: take the borders nearest the
        // input gutter.
        let gutter = row.iter().position(|s| *s == "›").unwrap();
        let left = row[..gutter].iter().rposition(|s| *s == "┃").unwrap();
        let right = gutter + row[gutter..].iter().position(|s| *s == "┃").unwrap();
        assert_eq!(right - left + 1, 80, "modal width");
        // One blank column on each side, and the text fills up to it.
        assert_eq!((row[left + 1], row[right - 1]), (" ", " "));
        assert_eq!(row[right - 2], "x");
        assert!(rows.iter().any(|r| r.concat().contains("edit remark")));
    }

    #[test]
    fn item_mode_frames_one_item_and_its_remarks() {
        let doc = Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            "- [ ] one\n- [ ] two\n  ^^^ why two\n- [x] three\n",
        )
        .unwrap();
        let mut app = app_with(doc);
        app.item_sel = Some(1);
        let mut term = ratatui::Terminal::new(TestBackend::new(70, 14)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let buffer = term.backend().buffer();
        let rows: Vec<String> = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect()
            })
            .collect();
        let two = rows.iter().position(|r| r.contains("[ ] two")).unwrap();
        // Thick border right around the item and its remark, nothing else.
        assert!(rows[two - 1].contains('┏'), "{rows:#?}");
        assert!(rows[two + 1].contains("^^^ why two"));
        assert!(rows[two + 2].contains('┗'), "{rows:#?}");
        assert!(!rows[two - 2].contains('┏'), "one is outside the frame");
        let corner = rows[two - 1].char_indices().count()
            - rows[two - 1].chars().rev().position(|c| c == '┏').unwrap()
            - 1;
        let accent = app.theme.selection.fg.unwrap();
        assert_eq!(buffer[(corner as u16, two as u16 - 1)].fg, accent);
    }

    #[test]
    fn long_lines_soft_wrap_with_a_hanging_indent() {
        let lines = wrap(
            vec![Span::raw("[ ] "), Span::raw("alpha beta gamma delta")],
            14,
            4,
        );
        let text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        assert_eq!(
            text,
            // "[ ] alpha beta" is exactly 14 columns: it fits.
            vec!["[ ] alpha beta ", "    gamma ", "    delta"]
        );
        // A word wider than the row is split, not lost.
        let text: Vec<String> = wrap(vec![Span::raw("abcdefghij")], 4, 0)
            .iter()
            .map(|l| l.to_string())
            .collect();
        assert_eq!(text, vec!["abcd", "efgh", "ij"]);
    }

    #[test]
    fn view_wraps_paragraphs_to_the_pane() {
        let long = "word ".repeat(40);
        let doc = Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            &format!("{}\n\nend marker\n", long.trim_end()),
        )
        .unwrap();
        let app = app_with(doc);
        let mut term = ratatui::Terminal::new(TestBackend::new(60, 20)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let buffer = term.backend().buffer();
        let words: usize = buffer
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<String>()
            .matches("word")
            .count();
        assert_eq!(words, 40, "every word visible, none clipped");
    }

    /// The rendered rows of `content` in a wide view pane.
    fn rendered(content: &str) -> (App, ratatui::buffer::Buffer, Vec<String>) {
        let doc = Doc::from_content(std::path::Path::new("specs/ctx.md"), content)
            .unwrap();
        let app = app_with(doc);
        let mut term = ratatui::Terminal::new(TestBackend::new(70, 20)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let buffer = term.backend().buffer().clone();
        let rows = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect()
            })
            .collect();
        (app, buffer, rows)
    }

    /// The rows `app` draws in a 70x20 terminal.
    fn drawn(app: &App) -> (ratatui::buffer::Buffer, Vec<String>) {
        let mut term = ratatui::Terminal::new(TestBackend::new(70, 20)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        let buffer = term.backend().buffer().clone();
        let rows = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect()
            })
            .collect();
        (buffer, rows)
    }

    fn doc() -> Doc {
        Doc::from_content(
            std::path::Path::new("specs/ctx.md"),
            "# Current Task Context: x\n\na paragraph\n",
        )
        .unwrap()
    }

    #[test]
    fn quit_prompt_draws_a_centered_box() {
        use ratatui::style::Modifier;
        let mut app = app_with(doc());
        app.confirm = Some(Pending::Quit);
        let (buffer, rows) = drawn(&app);
        let all = rows.join("\n");
        assert!(all.contains(" quit "), "title missing: {all}");
        assert!(all.contains("Quit specdev tui?"), "question missing");
        assert!(
            all.contains("y yes   n no   esc cancel"),
            "key line missing"
        );
        // Rounded border, 40 columns wide, in the middle of the screen.
        let top = rows.iter().find(|r| r.contains(" quit ")).expect("a box");
        let left = top.chars().position(|c| c == '╭').unwrap();
        let right = top.chars().position(|c| c == '╮').unwrap();
        assert_eq!(right - left + 1, 40);
        assert_eq!(left, (70 - 40) / 2);
        // The question and the key line are centered in the box.
        let question = rows
            .iter()
            .find(|r| r.contains("Quit specdev tui?"))
            .unwrap();
        let keys = rows.iter().find(|r| r.contains("esc cancel")).unwrap();
        let gaps = |row: &str, text: &str| -> (usize, usize) {
            let start = row[..row.find(text).unwrap()].chars().count();
            let end = start + text.chars().count();
            (start - (left + 2), (right - 1) - end)
        };
        let (qs, qe) = gaps(question, "Quit specdev tui?");
        assert!(qs.abs_diff(qe) <= 1, "question not centered: {question:?}");
        let (ks, ke) = gaps(keys, "y yes   n no   esc cancel");
        assert!(ks.abs_diff(ke) <= 1, "keys not centered: {keys:?}");
        // `y` and `n` carry their answer colors, `esc cancel` stays muted.
        let y = cell_of(&buffer, &rows, "y yes");
        assert!(y.modifier.contains(Modifier::BOLD));
        assert_eq!(y.fg, app.theme.checkbox_done.fg.unwrap());
        let n = cell_of(&buffer, &rows, "n no");
        assert!(n.modifier.contains(Modifier::BOLD));
        assert_eq!(n.fg, app.theme.remark.fg.unwrap());
        assert_eq!(
            cell_of(&buffer, &rows, "esc cancel").fg,
            app.theme.muted.fg.unwrap()
        );
    }

    #[test]
    fn delete_prompt_draws_the_same_box_with_its_question() {
        let mut app = app_with(doc());
        app.confirm = Some(Pending::Delete(3, "  ^^^ second".to_string()));
        let (_, rows) = drawn(&app);
        let all = rows.join("\n");
        assert!(all.contains(" delete remark "), "title missing: {all}");
        assert!(all.contains("Delete \"^^^ second\"?"), "question missing");
        assert!(
            all.contains("y yes   n no   esc cancel"),
            "key line missing"
        );
        assert!(rows.iter().any(|r| r.contains('╭')), "no box");
    }

    #[test]
    fn no_pending_confirmation_draws_no_box() {
        let app = app_with(doc());
        let (_, rows) = drawn(&app);
        let all = rows.join("\n");
        assert!(!all.contains("Quit specdev tui?"));
        assert!(!all.contains("y yes"));
        assert!(!all.contains("delete remark"));
        assert!(!rows.iter().any(|r| r.contains('╭')), "a box");
    }

    /// The cell where `needle` starts on the row that holds it.
    fn cell_of(
        buffer: &ratatui::buffer::Buffer,
        rows: &[String],
        needle: &str,
    ) -> ratatui::buffer::Cell {
        let y = rows.iter().position(|r| r.contains(needle)).unwrap();
        let byte = rows[y].find(needle).unwrap();
        let x = rows[y][..byte].chars().count() as u16;
        buffer[(x, y as u16)].clone()
    }

    #[test]
    fn inline_syntax_is_hidden_and_styled() {
        use ratatui::style::Modifier;
        let (app, buffer, rows) = rendered(
            "## Head `one`\n\n**Key:** run `cargo` *now*\n\n- **Lead:** `tool`\n",
        );
        let all = rows.join("\n");
        assert!(!all.contains("**") && !all.contains('`') && !all.contains("##"));
        assert!(all.contains("Key: run cargo now"), "{all}");
        let key = cell_of(&buffer, &rows, "Key:");
        assert!(key.modifier.contains(Modifier::BOLD));
        assert_eq!(
            cell_of(&buffer, &rows, "cargo").fg,
            app.theme.code.fg.unwrap()
        );
        let now = cell_of(&buffer, &rows, "now");
        assert!(now.modifier.contains(Modifier::ITALIC));
        let lead = cell_of(&buffer, &rows, "Lead:");
        assert!(lead.modifier.contains(Modifier::BOLD));
        assert_eq!(
            cell_of(&buffer, &rows, "tool").fg,
            app.theme.code.fg.unwrap()
        );
    }

    #[test]
    fn lists_show_numbers_nesting_and_source_gaps() {
        let (_, _, rows) =
            rendered("1. first\n2. second\n\ntext\n\n- a\n  - b\n\n- c\n");
        assert!(rows.iter().any(|r| r.contains("1. first")));
        assert!(rows.iter().any(|r| r.contains("2. second")));
        let a = rows.iter().position(|r| r.contains("- a")).unwrap();
        let column = |row: &str, s: &str| {
            row.chars().count() - row[row.find(s).unwrap()..].chars().count()
        };
        assert_eq!(
            column(&rows[a + 1], "- b"),
            column(&rows[a], "- a") + 2,
            "{rows:#?}"
        );
        assert!(!rows[a + 2].contains("- c"), "blank row before c");
        assert!(rows[a + 3].contains("- c"), "{rows:#?}");
    }

    #[test]
    fn styled_text_wraps_and_keeps_its_style() {
        let theme = Theme::resolve(&Palette::default()).unwrap();
        let inlines = crate::md::blocks("plain words then `code words here`\n")
            .remove(0)
            .inlines;
        let lines = wrap(styled(&inlines, Style::new(), &theme), 20, 0);
        assert!(lines.len() > 1);
        let last = lines.last().unwrap();
        let words = last.spans.iter().filter(|s| !s.content.is_empty());
        assert!(words.into_iter().all(|s| s.style.fg == theme.code.fg));
    }

    #[test]
    fn folded_done_shows_only_its_header() {
        let doc =
            Doc::from_content(std::path::Path::new("specs/ctx.md"), "x\n").unwrap();
        let mut app = app_with(doc);
        let file = |label: &str, group| Entry {
            path: std::path::PathBuf::from(format!("{label}.md")),
            label: label.to_string(),
            group,
            status: None,
            read_only: group == Group::Done,
        };
        app.browser = Browser::with_entries(vec![
            file("ctx", Group::Specs),
            file("0001-old", Group::Done),
        ]);
        app.items = app.browser.flat(false);
        let mut term = ratatui::Terminal::new(TestBackend::new(80, 12)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let plain: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(plain.contains("done (1)"));
        assert!(!plain.contains("0001-old"));
    }
}

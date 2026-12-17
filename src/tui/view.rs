//! The document view: block and item modes, scroll and paging. Owner: coder (task 0048).
//!
//! The component owns its cursor and its layout: the open file (pushed by
//! the model), the selected block, the picked list item, and — written by
//! `view` and read by the page keys — the first visible row, the visible
//! rows, and the row each block starts on.

use std::ops::Range;

use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, Key, KeyModifiers, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::buffer::Buffer;
use tuirealm::ratatui::layout::Rect;
use tuirealm::ratatui::style::Style;
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{Block, BorderType, Paragraph, Widget};
use tuirealm::state::{State, StateValue};

use crate::md::{DocKind, InlineSpan, Marker};

use super::app::{Msg, pane_block, quit_now};
use super::browser::Group;
use super::doc::Doc;
use super::theme::Theme;

pub struct DocView {
    props: Props,
    theme: Theme,
    /// The open file, pushed by the model; `None` until one is previewed.
    doc: Option<Doc>,
    /// The selected block.
    sel: usize,
    /// Item mode (`>` on a list): the cursor is on one item of that list.
    item: Option<usize>,
    /// First visible row of the view. A draw keeps context around the
    /// selection and only scrolls when that context would leave.
    scroll: u16,
    /// Last vertical movement, used to keep the next whole item visible in
    /// that direction as well as a two-line margin.
    direction: i32,
    /// Visible rows of the view, from the last draw; PageUp/PageDown move
    /// by these.
    rows: u16,
    /// Top row of each block on the layout canvas, from the last draw.
    tops: Vec<u16>,
    /// One-based source lines shown by an unconfirmed stored-task prediction.
    muted: Vec<usize>,
    /// `[tui] gutter`: show source line numbers beside blocks when the view
    /// is wide enough.
    gutter: bool,
}

impl DocView {
    pub fn new(theme: Theme) -> Self {
        Self {
            props: Props::default(),
            theme,
            doc: None,
            sel: 0,
            item: None,
            scroll: 0,
            direction: 1,
            rows: 0,
            tops: Vec::new(),
            muted: Vec::new(),
            gutter: true,
        }
    }

    /// Swap the palette without remounting: the document, cursor, item mode,
    /// and scroll stay as they are.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Turn the source-line gutter on or off (`[tui] gutter`).
    pub fn set_gutter(&mut self, gutter: bool) {
        self.gutter = gutter;
    }

    /// Gray predicted source lines until the store confirms their write.
    pub fn set_muted_lines(&mut self, lines: &[usize]) {
        self.muted = lines.to_vec();
    }

    /// Focused, or still drawn as the active pane under a popup: the model
    /// sets `AlwaysActive` on the pane a popup opened over.
    fn active(&self) -> bool {
        [Attribute::Focus, Attribute::AlwaysActive]
            .into_iter()
            .any(|attr| matches!(self.props.get(attr), Some(AttrValue::Flag(true))))
    }

    /// A newly previewed file: the cursor and the view start at its top.
    /// The block tops belonged to the other file: the page keys take single
    /// steps until the next draw lays this one out.
    pub fn open(&mut self, doc: Doc) {
        self.doc = Some(doc);
        self.sel = 0;
        self.item = None;
        self.scroll = 0;
        self.direction = 1;
        self.tops.clear();
        self.muted.clear();
    }

    /// The open file, re-read from disk: the cursor stays on the same block,
    /// else on the nearest one that still starts at or before it.
    pub fn reload(&mut self, doc: Doc) {
        let previous = self.sel;
        let sel = match self.doc.as_ref().filter(|old| previous < old.blocks.len())
        {
            Some(old) => doc.reanchor(old.anchor(previous), previous),
            None => 0,
        };
        // Item mode survives while the block is still a list.
        self.item = match (doc.blocks.get(sel).map(|b| &b.md.kind), self.item) {
            (Some(DocKind::List { items }), Some(i)) if !items.is_empty() => {
                Some(i.min(items.len() - 1))
            }
            _ => None,
        };
        self.doc = Some(doc);
        self.sel = sel;
        self.muted.clear();
    }

    /// The file is gone (deleted or unreadable): the view empties.
    pub fn clear(&mut self) {
        self.doc = None;
        self.muted.clear();
    }

    /// What the cursor is on: the block, and the picked item in item mode.
    pub fn target(&self) -> Option<(usize, Option<usize>)> {
        self.doc
            .as_ref()?
            .blocks
            .get(self.sel)
            .map(|_| (self.sel, self.item))
    }

    pub fn in_item_mode(&self) -> bool {
        self.item.is_some()
    }

    /// Leave item mode; returns whether there was a list to leave.
    pub fn leave_items(&mut self) -> bool {
        self.item.take().is_some()
    }

    /// `>` on a list block: put the cursor on its first item.
    fn enter_items(&mut self) -> Option<Msg> {
        let Some(doc) = &self.doc else {
            return None;
        };
        if self.item.is_some() {
            return None;
        }
        match doc.blocks.get(self.sel).map(|b| &b.md.kind) {
            Some(DocKind::List { items }) if !items.is_empty() => {
                self.item = Some(0)
            }
            _ => {
                return Some(Msg::Notice(
                    "> picks items of a list block".to_string(),
                ));
            }
        }
        None
    }

    fn move_selection(&mut self, delta: i32) {
        let Some(doc) = &self.doc else {
            return;
        };
        let previous = (self.sel, self.item);
        let len = doc.blocks.len() as i32;
        if len == 0 {
            return;
        }
        // Item mode walks the list; past either end it leaves the list
        // onto the neighboring block.
        if let Some(item) = self.item {
            let count = doc.blocks.get(self.sel).map_or(0, |b| match &b.md.kind {
                DocKind::List { items } => items.len() as i32,
                _ => 0,
            });
            let next = item as i32 + delta;
            if (0..count).contains(&next) {
                self.item = Some(next as usize);
                self.direction = delta;
                return;
            }
            self.item = None;
        }
        self.sel = (self.sel as i32 + delta).clamp(0, len - 1) as usize;
        if (self.sel, self.item) != previous {
            self.direction = delta;
        }
    }

    /// PageUp/PageDown: one page of the view, using the layout of the last
    /// draw. Before any draw it is a single step.
    fn page(&mut self, delta: i32) {
        let Some(&top) = self.tops.get(self.sel) else {
            self.move_selection(delta);
            return;
        };
        let blocks = self.doc.as_ref().map_or(0, |d| d.blocks.len());
        if self.rows == 0 || self.tops.len() < 2 || self.tops.len() != blocks {
            self.move_selection(delta);
            return;
        }
        self.item = None;
        let previous = self.sel;
        let last = self.tops.len() - 1;
        // The block a page away, but always at least one block.
        self.sel = if delta > 0 {
            let far = top.saturating_add(self.rows);
            let i = self.tops.iter().rposition(|&t| t <= far).unwrap_or(0);
            i.max(self.sel + 1).min(last)
        } else {
            let near = top.saturating_sub(self.rows);
            let i = self.tops.iter().position(|&t| t >= near).unwrap_or(0);
            i.min(self.sel.saturating_sub(1))
        };
        if self.sel != previous {
            self.direction = delta;
        }
    }

    /// How a block is framed in the view.
    fn block_view(&self, doc: &Doc, index: usize, pane_width: u16) -> BlockView {
        let theme = &self.theme;
        let selected = self.active() && index == self.sel;
        let vb = &doc.blocks[index];
        let width = pane_width.saturating_sub(2) as usize;
        let src = |n: usize| doc.lines.get(n - 1).cloned().unwrap_or_default();
        let muted = |n: usize| self.muted.contains(&n);
        let wrapped = |style: Style, hang: usize| -> Vec<Line<'static>> {
            vb.md
                .lines
                .clone()
                .flat_map(|n| {
                    let style = if muted(n) { theme.muted } else { style };
                    wrap(vec![Span::styled(src(n), style)], width, hang)
                })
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
            items: Vec::new(),
            picked: None,
        };
        match &vb.md.kind {
            DocKind::FrontMatter => view(wrapped(theme.frontmatter, 2), plain),
            DocKind::Heading { level } => {
                if vb.md.lines.clone().any(&muted) {
                    return view(wrapped(theme.muted, 2), plain);
                }
                let indent = "  ".repeat(level.saturating_sub(1) as usize);
                let hang = indent.len();
                let mut spans = vec![Span::raw(indent)];
                spans.extend(styled(&vb.md.inlines, theme.heading, theme));
                view(wrap(spans, width, hang), plain)
            }
            DocKind::Paragraph { marker: None } => {
                if vb.md.lines.clone().any(&muted) {
                    return view(wrapped(theme.muted, 0), plain);
                }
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
                let picked = if selected { self.item } else { None };
                let mut lines = Vec::new();
                let mut item_ranges: Vec<Range<usize>> =
                    Vec::with_capacity(items.len());
                let mut range = None;
                for (n, item) in items.iter().enumerate() {
                    // Blank lines between bullets in the source stay visible.
                    if n > 0 && src(item.line - 1).trim().is_empty() {
                        lines.push(Line::default());
                    }
                    let start = lines.len();
                    let (glyph, style) = match (item.checked, item.number) {
                        (Some(true), _) => {
                            ("[x] ".to_string(), theme.checkbox_done)
                        }
                        (Some(false), _) => {
                            ("[ ] ".to_string(), theme.checkbox_open)
                        }
                        (None, Some(number)) => {
                            (format!("{number}. "), theme.muted)
                        }
                        (None, None) => ("- ".to_string(), Style::new()),
                    };
                    let item_muted = muted(item.line);
                    let style = if item_muted { theme.muted } else { style };
                    let indent = "  ".repeat(item.depth);
                    let hang = indent.len() + glyph.len();
                    let mut spans =
                        vec![Span::raw(indent.clone()), Span::styled(glyph, style)];
                    spans.extend(styled(&item.inlines, Style::new(), theme));
                    if item_muted {
                        for span in &mut spans[1..] {
                            span.style = theme.muted;
                        }
                    }
                    lines.extend(wrap(spans, width, hang));
                    for (line, marker) in &item.markers {
                        let style = match marker {
                            Marker::Answer => theme.answer,
                            Marker::Remark => theme.remark,
                        };
                        let style = if muted(*line) { theme.muted } else { style };
                        let text = format!("{indent}    {}", src(*line).trim());
                        let hang = indent.len() + 8;
                        lines.extend(wrap(
                            vec![Span::styled(text, style)],
                            width,
                            hang,
                        ));
                    }
                    item_ranges.push(start..lines.len());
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
                    items: item_ranges,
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
                    .map(|n| {
                        let style = if muted(n) { theme.muted } else { style };
                        Line::styled(src(n), style)
                    })
                    .collect();
                view(lines, plain)
            }
        }
    }
}

/// Markdown laid out as plain lines, with the same wrapping and styles as
/// the document view, for the mail screen's message bodies.
pub(super) fn markdown_lines(
    doc: &Doc,
    width: u16,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let view = DocView::new(theme.clone());
    let mut lines = Vec::new();
    for (i, _) in doc.blocks.iter().enumerate() {
        if i > 0 {
            lines.push(Line::default());
        }
        let block = view.block_view(doc, i, width.saturating_add(2));
        lines.extend(block.lines);
    }
    lines
}

impl Component for DocView {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let theme = &self.theme;
        let active = self.active();
        let Some(doc) = &self.doc else {
            let block = pane_block(" view ", active, theme);
            let inner = block.inner(area);
            f.render_widget(block, area);
            f.render_widget(
                Paragraph::new("select a file in the files pane")
                    .style(theme.muted),
                inner,
            );
            return;
        };
        let title = format!(" {} ", doc.path.display());
        let block = pane_block(title, active, theme);
        let inner = block.inner(area);
        f.render_widget(block, area);
        if inner.width < 4 || inner.height == 0 {
            return;
        }

        // Soft wrapping makes heights depend on the width, so the whole document
        // is laid out on a canvas first and the window is copied out of it —
        // a block half scrolled off the top still clips cleanly.
        //
        // The left gutter takes its columns out of the block width; it is
        // hidden on a narrow view or when `[tui] gutter = false`.
        let widest = doc
            .blocks
            .iter()
            .map(|block| *block.md.lines.start())
            .max()
            .unwrap_or(0);
        let digits = widest.to_string().len();
        let show_gutter =
            self.gutter && !doc.blocks.is_empty() && area.width >= GUTTER_MIN_WIDTH;
        let gutter_cols = if show_gutter { digits as u16 + 1 } else { 0 };
        let content_width = inner.width.saturating_sub(gutter_cols);
        let views: Vec<BlockView> = (0..doc.blocks.len())
            .map(|i| self.block_view(doc, i, content_width))
            .collect();
        let total: u16 = views.iter().map(|v| v.height() + 1).sum(); // +1 spacing
        let mut canvas = Buffer::empty(Rect::new(0, 0, inner.width, total.max(1)));
        let mut top = 0u16;
        let mut cursor = (0u16, 0u16);
        let mut tops = Vec::with_capacity(views.len());
        for (i, view) in views.iter().enumerate() {
            tops.push(top);
            let area = Rect::new(gutter_cols, top, content_width, view.height());
            let picked = draw_view(&mut canvas, area, theme, view);
            if show_gutter {
                let line = *doc.blocks[i].md.lines.start();
                let style = if self.active() && i == self.sel {
                    theme.selection
                } else {
                    theme.muted.dim()
                };
                let number = format!("{line:>digits$}");
                // Beside the first content line, past the frame when framed.
                let row = top + u16::from(!matches!(view.border, Border::None));
                canvas.set_string(0, row, &number, style);
            }
            if i == self.sel {
                // In item mode, follow the item, not the whole list.
                cursor =
                    picked.unwrap_or((top, top + view.height().saturating_sub(1)));
            }
            top += view.height() + 1;
        }
        // The layout data the page keys read, written by the draw that owns it.
        let height = inner.height;
        self.rows = height;
        self.tops = tops;
        let (before, after) = if let Some(item) = self.item {
            let view = &views[self.sel];
            (
                item_rows(view, self.tops[self.sel], item.saturating_sub(1))
                    .filter(|_| item > 0),
                item_rows(view, self.tops[self.sel], item.saturating_add(1)),
            )
        } else if self.sel > 0 {
            let previous = self.sel - 1;
            (
                Some((
                    self.tops[previous],
                    self.tops[previous] + views[previous].height() - 1,
                )),
                (self.sel + 1 < views.len()).then(|| {
                    let next = self.sel + 1;
                    (self.tops[next], self.tops[next] + views[next].height() - 1)
                }),
            )
        } else {
            (
                None,
                (self.sel + 1 < views.len()).then(|| {
                    let next = self.sel + 1;
                    (self.tops[next], self.tops[next] + views[next].height() - 1)
                }),
            )
        };
        let scroll = scroll_with_margin(
            self.scroll,
            cursor,
            self.direction,
            before,
            after,
            height,
            total,
        );
        self.scroll = scroll;
        let buf = f.buffer_mut();
        for y in 0..height.min(total.saturating_sub(scroll)) {
            for x in 0..inner.width {
                buf[(inner.x + x, inner.y + y)] = canvas[(x, scroll + y)].clone();
            }
        }
    }

    fn query<'a>(&'a self, attr: Attribute) -> Option<QueryResult<'a>> {
        self.props.get_for_query(attr)
    }

    fn attr(&mut self, attr: Attribute, value: AttrValue) {
        self.props.set(attr, value);
    }

    /// The selected block.
    fn state(&self) -> State {
        State::Single(StateValue::Usize(self.sel))
    }

    fn perform(&mut self, cmd: Cmd) -> CmdResult {
        CmdResult::Invalid(cmd)
    }
}

impl AppComponent<Msg, NoUserEvent> for DocView {
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        let Event::Keyboard(key) = ev else {
            return None;
        };
        if let Some(msg) = quit_now(*key) {
            return Some(msg);
        }
        match key.code {
            Key::Char('q') => Some(Msg::Quit),
            Key::Tab | Key::BackTab => Some(Msg::SwitchScreen),
            Key::Char('?') => Some(Msg::ShowHelp),
            Key::Char('L') => Some(Msg::ShowLegend),
            Key::Char('b') => Some(Msg::ToggleFiles),
            Key::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Msg::ShowPalette)
            }
            Key::Char('t') => Some(Msg::JumpTo(Group::Tasks)),
            Key::Char('d') => Some(Msg::Delete {
                block: self.sel,
                item: self.item,
            }),
            Key::Char('r') => Some(Msg::JumpTo(Group::Tracks)),
            Key::Char('s') => Some(Msg::JumpTo(Group::Specs)),
            Key::Char('>') | Key::Right | Key::Char('l') => self.enter_items(),
            Key::Char('<') => {
                self.item = None;
                None
            }
            // Esc leaves item mode before it leaves the view, and only then quits.
            Key::Esc => match (self.item.take(), self.doc.is_some()) {
                (Some(_), _) => None,
                (None, true) => Some(Msg::FocusFiles),
                (None, false) => Some(Msg::Quit),
            },
            Key::Up | Key::Char('k') => {
                self.move_selection(-1);
                None
            }
            Key::Down | Key::Char('j') => {
                self.move_selection(1);
                None
            }
            Key::PageUp => {
                self.page(-1);
                None
            }
            Key::PageDown => {
                self.page(1);
                None
            }
            // ← walks left: out of the list, else to the files.
            Key::Left | Key::Char('h') => {
                (self.item.take().is_none()).then_some(Msg::FocusFiles)
            }
            Key::Char('[') => Some(Msg::JumpGroup(-1)),
            Key::Char(']') => Some(Msg::JumpGroup(1)),
            Key::Enter => Some(Msg::EditCursor),
            Key::Char('g') | Key::Char('c') => Some(Msg::ComposeCursor),
            Key::Char('e') => Some(Msg::EditCursor),
            _ => None,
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
    /// Every list item's row range in `lines`.
    items: Vec<Range<usize>>,
    /// Item mode: the picked item's row range in `lines`.
    picked: Option<Range<usize>>,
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

const SCROLL_MARGIN: u16 = 2;
/// The source-line gutter hides when the view pane is narrower than this.
const GUTTER_MIN_WIDTH: u16 = 60;

/// The picked item's frame in document rows, inclusive of both borders.
fn item_rows(view: &BlockView, top: u16, item: usize) -> Option<(u16, u16)> {
    let lines = view.items.get(item)?;
    let frame = u16::from(!matches!(view.border, Border::None));
    let start = top
        .saturating_add(frame)
        .saturating_add(u16::try_from(lines.start).unwrap_or(u16::MAX));
    let end = start
        .saturating_add(u16::try_from(lines.len()).unwrap_or(u16::MAX))
        .saturating_add(1);
    Some((start, end))
}

/// Keep two rows beyond the selection in the direction of travel, or the
/// whole neighboring block or item when that needs more. A selection taller
/// than the pane keeps its top visible instead of chasing its off-screen bottom.
fn scroll_with_margin(
    current: u16,
    cursor: (u16, u16),
    direction: i32,
    before: Option<(u16, u16)>,
    after: Option<(u16, u16)>,
    height: u16,
    total: u16,
) -> u16 {
    let max_scroll = total.saturating_sub(height);
    if cursor.1.saturating_sub(cursor.0).saturating_add(1) > height {
        return cursor.0.min(max_scroll);
    }
    let top = if direction < 0 {
        before.map_or(cursor.0.saturating_sub(SCROLL_MARGIN), |(start, _)| start)
    } else {
        cursor.0
    };
    let bottom = if direction > 0 {
        let lines = cursor.1.saturating_add(1).saturating_add(SCROLL_MARGIN);
        after.map_or(lines, |(_, end)| lines.max(end.saturating_add(1)))
    } else {
        cursor.1.saturating_add(1)
    };
    let mut scroll = current.min(max_scroll);
    if scroll > top {
        scroll = top;
    }
    if scroll.saturating_add(height) < bottom {
        scroll = bottom.saturating_sub(height);
    }
    scroll.min(max_scroll)
}

/// Inline text as styled spans over `base`: the Markdown syntax is already
/// gone, its meaning is carried by the style.
fn styled(
    inlines: &[InlineSpan],
    base: Style,
    theme: &Theme,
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
    theme: &Theme,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Palette;
    use std::path::Path;
    use tuirealm::event::KeyEvent;
    use tuirealm::ratatui::Terminal;
    use tuirealm::ratatui::backend::TestBackend;
    use tuirealm::ratatui::buffer::Cell;
    use tuirealm::ratatui::style::Modifier;

    /// The view on a file with this content, focused, cursor on its first block.
    fn doc_view(content: &str) -> DocView {
        let mut view = DocView::new(Theme::resolve(&Palette::default()).unwrap());
        view.attr(Attribute::Focus, AttrValue::Flag(true));
        view.open(Doc::from_content(Path::new("specs/ctx.md"), content).unwrap());
        view
    }

    fn key(code: Key) -> Event<NoUserEvent> {
        Event::Keyboard(KeyEvent::from(code))
    }

    /// Draw `view` on a `width` × `height` screen: the cells and the text by row.
    fn drawn(view: &mut DocView, width: u16, height: u16) -> (Buffer, Vec<String>) {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| view.view(f, f.area())).unwrap();
        let buffer = term.backend().buffer().clone();
        let rows = (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        (buffer, rows)
    }

    /// The cell where `needle` starts on the row that holds it.
    fn cell_of(buffer: &Buffer, rows: &[String], needle: &str) -> Cell {
        let y = rows.iter().position(|r| r.contains(needle)).unwrap();
        let x = rows[y][..rows[y].find(needle).unwrap()].chars().count() as u16;
        buffer[(x, y as u16)].clone()
    }

    #[test]
    fn keys_become_messages() {
        let mut view = doc_view("para\n\n^^^ note\n");
        view.sel = 1;
        let cases: Vec<(Key, Option<Msg>)> = vec![
            (Key::Char('q'), Some(Msg::Quit)),
            (Key::Tab, Some(Msg::SwitchScreen)),
            (Key::BackTab, Some(Msg::SwitchScreen)),
            (Key::Char('?'), Some(Msg::ShowHelp)),
            (Key::Char('L'), Some(Msg::ShowLegend)),
            (Key::Char('b'), Some(Msg::ToggleFiles)),
            (Key::Char('t'), Some(Msg::JumpTo(Group::Tasks))),
            (
                Key::Char('d'),
                Some(Msg::Delete {
                    block: 1,
                    item: None,
                }),
            ),
            (Key::Char('r'), Some(Msg::JumpTo(Group::Tracks))),
            (Key::Char('s'), Some(Msg::JumpTo(Group::Specs))),
            (Key::Char('['), Some(Msg::JumpGroup(-1))),
            (Key::Char(']'), Some(Msg::JumpGroup(1))),
            (Key::Enter, Some(Msg::EditCursor)),
            (Key::Char('g'), Some(Msg::ComposeCursor)),
            (Key::Char('c'), Some(Msg::ComposeCursor)),
            (Key::Char('e'), Some(Msg::EditCursor)),
            (Key::Left, Some(Msg::FocusFiles)),
            (Key::Char('h'), Some(Msg::FocusFiles)),
            (Key::Esc, Some(Msg::FocusFiles)),
            (Key::Char('<'), None),
        ];
        for (code, expected) in cases {
            assert_eq!(view.on(&key(code)), expected, "{code:?}");
        }
        // Nothing but keys reach the view.
        assert_eq!(view.on(&Event::Tick), None);
        assert_eq!(view.on(&Event::WindowResize(80, 24)), None);
        // A key event outside what the component handles still returns None
        // and changes nothing.
        assert_eq!(view.on(&key(Key::Home)), None);
        assert_eq!(view.target(), Some((1, None)));
    }

    #[test]
    fn esc_quits_only_when_the_view_is_empty() {
        let mut view = doc_view("x\n");
        view.clear();
        assert_eq!(view.on(&key(Key::Esc)), Some(Msg::Quit));
        assert_eq!(view.target(), None);
    }

    #[test]
    fn item_mode_walks_items_and_leaves_it_first() {
        let mut view = doc_view("## Plan\n\n- [ ] one\n- [ ] two\n\ntail\n");
        // `>` on a non-list block refuses with a notice.
        assert_eq!(
            view.on(&key(Key::Char('>'))),
            Some(Msg::Notice("> picks items of a list block".to_string()))
        );
        assert_eq!(view.target(), Some((0, None)));
        // On a list: the first item, then down the list.
        view.sel = 1;
        assert_eq!(view.on(&key(Key::Char('>'))), None);
        assert_eq!(view.target(), Some((1, Some(0))));
        view.on(&key(Key::Down));
        assert_eq!(view.target(), Some((1, Some(1))));
        // `>` again changes nothing.
        assert_eq!(view.on(&key(Key::Right)), None);
        assert_eq!(view.target(), Some((1, Some(1))));
        // Past the last item: leaves the list onto the next block.
        view.on(&key(Key::Down));
        assert_eq!(view.target(), Some((2, None)));
        // Past the first item: leaves it onto the block before.
        view.sel = 1;
        view.item = Some(0);
        view.on(&key(Key::Up));
        assert_eq!(view.target(), Some((0, None)));
        // `<` leaves the list and stays on it.
        view.sel = 1;
        view.item = Some(1);
        assert_eq!(view.on(&key(Key::Char('<'))), None);
        assert_eq!(view.target(), Some((1, None)));
        // ← in item mode leaves the list; in block mode it goes to the files.
        view.item = Some(0);
        assert_eq!(view.on(&key(Key::Left)), None);
        assert_eq!(view.target(), Some((1, None)));
        assert_eq!(view.on(&key(Key::Char('h'))), Some(Msg::FocusFiles));
        // Esc leaves item mode before it leaves the view.
        view.item = Some(0);
        assert_eq!(view.on(&key(Key::Esc)), None);
        assert_eq!(view.target(), Some((1, None)));
        assert_eq!(view.on(&key(Key::Esc)), Some(Msg::FocusFiles));
    }

    #[test]
    fn block_keys_move_the_cursor() {
        let mut view = doc_view("a\n\nb\n\nc\n");
        view.on(&key(Key::Up));
        assert_eq!(view.target(), Some((0, None)));
        view.on(&key(Key::Down));
        view.on(&key(Key::Char('j')));
        view.on(&key(Key::Char('j')));
        assert_eq!(view.target(), Some((2, None)));
        view.on(&key(Key::Char('k')));
        assert_eq!(view.target(), Some((1, None)));
        assert_eq!(view.state(), State::Single(StateValue::Usize(1)));
        // An empty file has nothing to move to.
        let mut empty = doc_view("");
        empty.open(Doc::from_content(Path::new("specs/ctx.md"), "").unwrap());
        empty.on(&key(Key::Down));
        assert_eq!(empty.target(), None);
    }

    #[test]
    fn page_keys_use_the_layout_of_the_last_draw() {
        let content = (0..6).map(|i| format!("p{i}\n\n")).collect::<String>();
        let mut view = doc_view(&content);
        // Before a draw: one step.
        view.on(&key(Key::PageDown));
        assert_eq!(view.target(), Some((1, None)));
        // Block 3 is tall (rows 9..19); a page is 5 rows.
        view.tops = vec![0, 3, 6, 9, 20, 22];
        view.rows = 5;
        view.on(&key(Key::PageDown));
        assert_eq!(view.sel, 2); // from row 3, the last block by row 8
        view.on(&key(Key::PageDown));
        assert_eq!(view.sel, 3);
        view.on(&key(Key::PageDown));
        assert_eq!(view.sel, 4); // nothing starts by row 14: one block anyway
        view.on(&key(Key::PageDown));
        view.on(&key(Key::PageDown));
        assert_eq!(view.sel, 5); // clamped
        view.on(&key(Key::PageUp));
        assert_eq!(view.sel, 4); // from row 22, the first block from row 17
        view.on(&key(Key::PageUp));
        assert_eq!(view.sel, 3);
        view.on(&key(Key::PageUp));
        assert_eq!(view.sel, 2); // from row 9, the first block from row 4
        // Paging leaves item mode: from row 0, the last block by row 5 is 1.
        view.sel = 0;
        view.item = Some(0);
        view.on(&key(Key::PageDown));
        assert_eq!(view.target(), Some((1, None)));
        // A layout that no longer matches the file (it gained a block): one step.
        view.tops = vec![0, 3];
        view.on(&key(Key::PageDown));
        assert_eq!(view.target(), Some((2, None)));
    }

    #[test]
    fn the_draw_records_rows_and_block_tops() {
        let content = (0..6).map(|i| format!("p{i}\n\n")).collect::<String>();
        let mut view = doc_view(&content);
        assert_eq!((view.rows, view.tops.clone()), (0, Vec::<u16>::new()));
        drawn(&mut view, 42, 18);
        // 18 rows minus the frame: the first block is selected, so it is
        // three rows tall (frame + line) where the others are one.
        assert_eq!(view.rows, 16);
        assert_eq!(view.tops, vec![0, 4, 6, 8, 10, 12]);
        // A one-row page from the top: the last block starting by row 1.
        view.rows = 1;
        view.on(&key(Key::PageDown));
        assert_eq!(view.sel, 1);
    }

    #[test]
    fn open_and_clear_reset_the_cursor() {
        let mut view = doc_view("a\n\nb\n\nc\n");
        view.sel = 2;
        view.scroll = 9;
        view.rows = 7;
        view.open(Doc::from_content(Path::new("specs/ctx.md"), "x\n").unwrap());
        assert_eq!((view.target(), view.scroll), (Some((0, None)), 0));
        // `open` is for another file: the stale layout goes with it.
        assert!(view.tops.is_empty());
        view.clear();
        assert_eq!(view.target(), None);
        assert!(!view.in_item_mode());
    }

    #[test]
    fn reload_keeps_the_place() {
        // Blocks of distinct lengths, so a span names one block.
        let mut view = doc_view("a\n\nb\n\nccc\nddd\n");
        view.sel = 2;
        view.scroll = 3;
        let reload = |view: &mut DocView, content: &str| {
            view.reload(
                Doc::from_content(Path::new("specs/ctx.md"), content).unwrap(),
            );
        };
        // Edited below the cursor: the block keeps its lines, the cursor stays.
        reload(&mut view, "a\n\nb\n\nccc\nddd\n\n^^^ note\n");
        assert_eq!(view.target(), Some((2, None)));
        assert_eq!(view.scroll, 3);
        // Lines gone above: the nearest block that starts at or before it.
        reload(&mut view, "a\n\nccc\nddd\n");
        assert_eq!(view.target(), Some((1, None)));
        // The block is gone: the nearest one before it.
        reload(&mut view, "a\n");
        assert_eq!(view.target(), Some((0, None)));
        // An empty file: the top, and no panic on the next reload.
        reload(&mut view, "");
        assert_eq!(view.target(), None);
        reload(&mut view, "a\n\nb\n");
        assert_eq!(view.target(), Some((0, None)));
    }

    #[test]
    fn reload_keeps_item_mode_while_the_block_is_a_list() {
        let mut view = doc_view("- one\n- two\n- three\n\ntail\n");
        view.sel = 0;
        view.on(&key(Key::Char('>')));
        view.on(&key(Key::Down));
        view.on(&key(Key::Down));
        assert_eq!(view.target(), Some((0, Some(2))));
        let reload = |view: &mut DocView, content: &str| {
            view.reload(
                Doc::from_content(Path::new("specs/ctx.md"), content).unwrap(),
            );
        };
        // One item fewer: the cursor is clamped onto the list.
        reload(&mut view, "- one\n- two\n\ntail\n");
        assert_eq!(view.target(), Some((0, Some(1))));
        // The list shrank to nothing or turned into prose: back to block mode.
        reload(&mut view, "prose now\n\ntail\n");
        assert_eq!(view.target(), Some((0, None)));
        reload(&mut view, "- again\n\ntail\n");
        assert_eq!(view.target(), Some((0, None)));
    }

    #[test]
    fn renders_blocks_and_marker_box() {
        let mut view = doc_view(
            "# Current Task Context: x\n\na paragraph\n\n^^^ remark here\n&&& answer here\n",
        );
        let (_, rows) = drawn(&mut view, 60, 20);
        let plain = rows.join("\n");
        assert!(plain.contains("Current Task Context: x"), "heading missing");
        assert!(plain.contains("a paragraph"));
        assert!(plain.contains("^^^ remark here"));
        assert!(plain.contains("&&& answer here"));
        // The remark got a box: border corners exist somewhere on its rows.
        assert!(plain.contains('┌') || plain.contains('│'));
        // The frame carries the file name.
        assert!(plain.contains("specs/ctx.md"), "{plain}");
    }

    #[test]
    fn an_empty_view_says_so() {
        let mut view = DocView::new(Theme::resolve(&Palette::default()).unwrap());
        let (_, rows) = drawn(&mut view, 60, 20);
        assert!(rows.join("\n").contains("select a file in the files pane"));
    }

    #[test]
    fn item_mode_frames_one_item_and_its_remarks() {
        let mut view =
            doc_view("- [ ] one\n- [ ] two\n  ^^^ why two\n- [x] three\n");
        view.item = Some(1);
        let (buffer, rows) = drawn(&mut view, 52, 14);
        let two = rows.iter().position(|r| r.contains("[ ] two")).unwrap();
        // Thick border right around the item and its remark, nothing else.
        assert!(rows[two - 1].contains('┏'), "{rows:#?}");
        assert!(rows[two + 1].contains("^^^ why two"));
        assert!(rows[two + 2].contains('┗'), "{rows:#?}");
        assert!(!rows[two - 2].contains('┏'), "one is outside the frame");
        let corner = rows[two - 1].chars().count()
            - rows[two - 1].chars().rev().position(|c| c == '┏').unwrap()
            - 1;
        let accent = view.theme.selection.fg.unwrap();
        assert_eq!(buffer[(corner as u16, two as u16 - 1)].fg, accent);
    }

    #[test]
    fn the_active_flag_keeps_the_cursor_frame_under_a_popup() {
        let mut view = doc_view("a\n\n^^^ note\n\nb\n");
        view.sel = 1;
        // Unfocused: the remark shows its own rounded box, no cursor.
        view.attr(Attribute::Focus, AttrValue::Flag(false));
        let (_, rows) = drawn(&mut view, 52, 10);
        assert!(rows.iter().any(|r| r.contains('╭')), "{rows:#?}");
        assert!(!rows.iter().any(|r| r.contains('┏')), "{rows:#?}");
        // The pane a popup opened over keeps the cursor frame.
        view.attr(Attribute::AlwaysActive, AttrValue::Flag(true));
        let (_, rows) = drawn(&mut view, 52, 10);
        assert!(rows.iter().any(|r| r.contains('┏')), "{rows:#?}");
        assert!(!rows.iter().any(|r| r.contains('╭')), "{rows:#?}");
    }

    #[test]
    fn view_wraps_paragraphs_to_the_pane() {
        let long = "word ".repeat(40);
        let mut view = doc_view(&format!("{}\n\nend marker\n", long.trim_end()));
        let (buffer, _) = drawn(&mut view, 42, 18);
        let words: usize = buffer
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<String>()
            .matches("word")
            .count();
        assert_eq!(words, 40, "every word visible, none clipped");
    }

    #[test]
    fn moving_through_blocks_keeps_the_next_block_and_two_lines_visible() {
        let content = (0..40).map(|i| format!("line {i}\n\n")).collect::<String>();
        let mut view = doc_view(&content);
        drawn(&mut view, 42, 8);
        assert_eq!(view.scroll, 0);

        for selected in 1..40 {
            view.on(&key(Key::Down));
            let (_, rows) = drawn(&mut view, 42, 8);
            assert!(rows.join("\n").contains(&format!("line {selected}")));
            if selected + 1 < 40 {
                assert!(
                    rows.join("\n").contains(&format!("line {}", selected + 1)),
                    "the next block must stay visible: {rows:#?}"
                );
            }
        }
        // The document end may put the last selection on the bottom edge.
        assert!(view.scroll > 0);

        for selected in (0..39).rev() {
            view.on(&key(Key::Up));
            let (_, rows) = drawn(&mut view, 42, 8);
            assert!(rows.join("\n").contains(&format!("line {selected}")));
            if selected > 0 {
                assert!(
                    rows.join("\n").contains(&format!("line {}", selected - 1)),
                    "the previous block must stay visible: {rows:#?}"
                );
            }
        }
        assert_eq!(view.scroll, 0);
    }

    #[test]
    fn item_mode_keeps_the_neighboring_item_visible_in_both_directions() {
        let content = (0..20)
            .map(|i| format!("- item {i:02}\n"))
            .collect::<String>();
        let mut view = doc_view(&content);
        view.on(&key(Key::Char('>')));
        drawn(&mut view, 42, 8);

        for selected in 0..20 {
            if selected > 0 {
                view.on(&key(Key::Down));
            }
            let (_, rows) = drawn(&mut view, 42, 8);
            let screen = rows.join("\n");
            assert!(screen.contains(&format!("item {selected:02}")));
            if selected + 1 < 20 {
                assert!(
                    screen.contains(&format!("item {:02}", selected + 1)),
                    "the next item must stay visible: {rows:#?}"
                );
            }
        }

        for selected in (0..19).rev() {
            view.on(&key(Key::Up));
            let (_, rows) = drawn(&mut view, 42, 8);
            let screen = rows.join("\n");
            assert!(screen.contains(&format!("item {selected:02}")));
            if selected > 0 {
                assert!(
                    screen.contains(&format!("item {:02}", selected - 1)),
                    "the previous item must stay visible: {rows:#?}"
                );
            }
        }
    }

    #[test]
    fn a_tall_selection_shows_its_top() {
        let content = format!(
            "- [ ] tall\n{}\n- [ ] after\n",
            (0..12)
                .map(|i| format!("  ^^^ remark {i}\n"))
                .collect::<String>()
        );
        let mut view = doc_view(&content);
        view.item = Some(0);
        let (_, rows) = drawn(&mut view, 42, 8);
        let screen = rows.join("\n");
        assert!(rows[1].contains('┏'), "the item's top frame: {rows:#?}");
        assert!(screen.contains("tall"));
        assert!(screen.contains("remark 0"));
        assert!(!screen.contains("remark 11"));
        assert!(!screen.contains("after"));
    }

    #[test]
    fn paging_keeps_the_scroll_margin() {
        let content = (0..20).map(|i| format!("p{i}\n\n")).collect::<String>();
        let mut view = doc_view(&content);
        drawn(&mut view, 42, 8);

        view.on(&key(Key::PageDown));
        let selected = view.sel;
        let (_, rows) = drawn(&mut view, 42, 8);
        let screen = rows.join("\n");
        assert!(screen.contains(&format!("p{selected}")));
        assert!(
            screen.contains(&format!("p{}", selected + 1)),
            "the block after a page-down stays visible: {rows:#?}"
        );

        view.on(&key(Key::PageUp));
        let selected = view.sel;
        let (_, rows) = drawn(&mut view, 42, 8);
        let screen = rows.join("\n");
        assert!(screen.contains(&format!("p{selected}")));
        if selected > 0 {
            assert!(
                screen.contains(&format!("p{}", selected - 1)),
                "the block before a page-up stays visible: {rows:#?}"
            );
        }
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
        // A hanging indent too wide for the row is dropped, so the next
        // word starts a row instead of being split character by character.
        let text: Vec<String> = wrap(vec![Span::raw("aaa bbb")], 6, 4)
            .iter()
            .map(|l| l.to_string())
            .collect();
        assert_eq!(text, vec!["aaa ", "bbb"]);
    }

    #[test]
    fn inline_syntax_is_hidden_and_styled() {
        let mut view = doc_view(
            "## Head `one`\n\n**Key:** run `cargo` *now*\n\n- **Lead:** `tool`\n",
        );
        let (buffer, rows) = drawn(&mut view, 70, 20);
        let all = rows.join("\n");
        assert!(!all.contains("**") && !all.contains('`') && !all.contains("##"));
        assert!(all.contains("Key: run cargo now"), "{all}");
        let key = cell_of(&buffer, &rows, "Key:");
        assert!(key.modifier.contains(Modifier::BOLD));
        assert_eq!(
            cell_of(&buffer, &rows, "cargo").fg,
            view.theme.code.fg.unwrap()
        );
        let now = cell_of(&buffer, &rows, "now");
        assert!(now.modifier.contains(Modifier::ITALIC));
        let lead = cell_of(&buffer, &rows, "Lead:");
        assert!(lead.modifier.contains(Modifier::BOLD));
        assert_eq!(
            cell_of(&buffer, &rows, "tool").fg,
            view.theme.code.fg.unwrap()
        );
    }

    #[test]
    fn lists_show_numbers_nesting_and_source_gaps() {
        let mut view =
            doc_view("1. first\n2. second\n\ntext\n\n- a\n  - b\n\n- c\n");
        let (_, rows) = drawn(&mut view, 70, 20);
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
    fn gutter_numbers_match_the_first_source_line_of_each_block() {
        let content =
            "# Title\n\npara\n\n- one\n- two\n\n```rust\nlet a = 1;\n```\n\ntail\n";
        let mut view = doc_view(content);
        let (_, rows) = drawn(&mut view, 80, 30);
        // The widest number is 12: two digit columns, then a space.
        let gutter = |rows: &[String], needle: &str| {
            let row = rows
                .iter()
                .find(|r| r.contains(needle))
                .unwrap_or_else(|| panic!("{needle} not drawn: {rows:#?}"));
            row.chars().skip(1).take(3).collect::<String>()
        };
        assert_eq!(gutter(&rows, "Title"), " 1 ", "{rows:#?}");
        assert_eq!(gutter(&rows, "para"), " 3 ", "{rows:#?}");
        assert_eq!(gutter(&rows, "one"), " 5 ", "{rows:#?}");
        assert_eq!(gutter(&rows, "```rust"), " 8 ", "{rows:#?}");
        assert_eq!(gutter(&rows, "tail"), "12 ", "{rows:#?}");
    }

    #[test]
    fn the_cursor_blocks_gutter_number_is_highlighted() {
        let mut view = doc_view("a\n\nb\n");
        let (buffer, rows) = drawn(&mut view, 80, 12);
        let y_a = rows.iter().position(|r| r.contains("a")).unwrap();
        let y_b = rows.iter().position(|r| r.contains("b")).unwrap();
        // One digit column and a separating space, starting at the pane's
        // inner left edge.
        assert_eq!(buffer[(1, y_a as u16)].symbol(), "1");
        assert_eq!(buffer[(1, y_b as u16)].symbol(), "3");
        assert_eq!(buffer[(1, y_a as u16)].fg, view.theme.selection.fg.unwrap());
        assert_eq!(buffer[(1, y_b as u16)].fg, view.theme.muted.fg.unwrap());
        assert!(
            buffer[(1, y_b as u16)].modifier.contains(Modifier::DIM),
            "other numbers stay dim"
        );
    }

    #[test]
    fn gutter_is_hidden_when_narrow_or_off() {
        let mut view = doc_view("para\n");
        let row_at_para =
            |rows: &[String]| rows.iter().position(|r| r.contains("para")).unwrap();
        // Wide: the selected block's border sits past the number `1`.
        let (_, rows) = drawn(&mut view, 80, 10);
        let row = &rows[row_at_para(&rows)];
        assert_eq!(row.chars().nth(1), Some('1'), "{rows:#?}");
        assert_eq!(row.chars().nth(3), Some('┃'), "{rows:#?}");
        // Narrower than 60 columns: no gutter.
        let (_, rows) = drawn(&mut view, 59, 10);
        let row = &rows[row_at_para(&rows)];
        assert_eq!(row.chars().nth(1), Some('┃'), "{rows:#?}");
        // Off by configuration, even on a wide view.
        view.set_gutter(false);
        let (_, rows) = drawn(&mut view, 80, 10);
        let row = &rows[row_at_para(&rows)];
        assert_eq!(row.chars().nth(1), Some('┃'), "{rows:#?}");
    }

    #[test]
    fn gutter_keeps_block_and_item_targets() {
        let mut view = doc_view("# Head\n\n- one\n- two\n");
        drawn(&mut view, 80, 12);
        view.on(&key(Key::Down));
        view.on(&key(Key::Char('>')));
        view.on(&key(Key::Down));
        assert_eq!(view.target(), Some((1, Some(1))));
        let doc = view.doc.as_ref().unwrap();
        assert_eq!(doc.target_span(1, Some(1)), 4..=4);
        assert_eq!(doc.target_quote(1, Some(1)), "two");
        let out = doc.insert_remark(1, Some(1), "note").unwrap();
        assert_eq!(out, "# Head\n\n- one\n- two\n  ^^^ note\n");
    }

    #[test]
    fn a_tiny_pane_draws_its_frame_and_keeps_the_old_layout() {
        let mut view = doc_view("a\n\nb\n");
        drawn(&mut view, 42, 18);
        let tops = view.tops.clone();
        // Too small for content: nothing is laid out, the page keys keep
        // the last good layout instead of reading zeros.
        drawn(&mut view, 10, 2);
        assert_eq!((view.rows, view.tops.clone()), (16, tops));
    }
}

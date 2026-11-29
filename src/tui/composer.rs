//! The remark and task-comment composer: a quoted target over a one-line input.
//!
//! The model mounts the composer for one comment and umounts it when the
//! composer closes. Before it gets the focus, the model pushes what the box
//! shows through attributes (`ComposerPane::attributes` builds them):
//! `Title` is the box title, which also decides the hint on the bottom
//! border; `Text` is the quoted target; `Value` is the text the editor
//! opens with (a kept draft, the remark being reworded, or nothing). The
//! composer owns the text typed since and reports it: `Submit` on Enter,
//! `Cancel` on Esc, `Discard` on Enter with nothing typed. The draft and
//! the write stay with the model. `input.rs` stays the editor.

use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, Key, KeyEvent, KeyModifiers, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult, Title};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::crossterm::event::{
    KeyCode, KeyEvent as EditorKey, KeyModifiers as EditorModifiers,
};
use tuirealm::ratatui::layout::Rect;
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph};
use tuirealm::state::State;

use super::app::Msg;
use super::input::Input;
use super::theme::Theme;

/// The hints on the bottom border: Enter adds a remark, or saves the one
/// being reworded.
const ADDS: &str = " Enter adds ^^^ · Esc keeps draft ";
const ADDS_COMMENT: &str = " Enter adds comment · Esc keeps draft ";
const SAVES: &str = " Enter saves · Esc keeps draft ";

pub struct ComposerPane {
    props: Props,
    theme: Theme,
    /// The box title, which also says whether Enter adds or saves.
    title: String,
    /// The quoted target, above the input.
    quote: String,
    /// The text being written.
    input: Input,
}

impl ComposerPane {
    /// Box titles, as the model pushes them with `Title`.
    pub const COMMENT: &str = " comment ";
    pub const COMMENT_ON_ITEM: &str = " comment on item ";
    /// A stored task's timeline comment, rather than a Markdown `^^^` line.
    pub const TASK_COMMENT: &str = " task comment ";
    /// This title also switches the hint to saving.
    pub const EDIT_REMARK: &str = " edit remark ";

    pub fn new(theme: Theme) -> Self {
        Self {
            props: Props::default(),
            theme,
            title: Self::COMMENT.to_string(),
            quote: String::new(),
            input: Input::default(),
        }
    }

    /// What the model pushes before the composer gets the focus: the box
    /// title (`COMMENT`, `COMMENT_ON_ITEM`, or `EDIT_REMARK`), the quoted
    /// target, and the text the editor opens with.
    pub fn attributes(
        title: &'static str,
        quote: &str,
        text: &str,
    ) -> [(Attribute, AttrValue); 3] {
        [
            (Attribute::Title, AttrValue::Title(Title::from(title))),
            (Attribute::Text, AttrValue::String(quote.to_string())),
            (Attribute::Value, AttrValue::String(text.to_string())),
        ]
    }

    fn hint(&self) -> &'static str {
        if self.title.trim() == Self::EDIT_REMARK.trim() {
            SAVES
        } else if self.title.trim() == Self::TASK_COMMENT.trim() {
            ADDS_COMMENT
        } else {
            ADDS
        }
    }
}

impl Component for ComposerPane {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let theme = &self.theme;
        // Centered, compact, tall enough to read what you write: the quote
        // on top (up to four rows), then a wrapping input area.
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
        let block = Block::bordered()
            .border_type(BorderType::Thick)
            .border_style(theme.dialog)
            .padding(Padding::horizontal(1))
            .title(self.title.as_str())
            .title_style(theme.dialog.bold())
            .title_bottom(Line::styled(self.hint().to_string(), theme.muted));
        let inner = block.inner(popup);
        f.render_widget(Clear, popup);
        f.render_widget(block, popup);
        let w = inner.width.saturating_sub(2) as usize; // "> " / "  " gutter
        if inner.height < 3 || w < 4 {
            return;
        }

        let mut quote = wrap_chars(&self.quote, w);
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
        let text = self.input.text();
        let rows = wrap_chars(&text, w);
        let cursor = self.input.cursor();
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

    fn query<'a>(&'a self, attr: Attribute) -> Option<QueryResult<'a>> {
        self.props.get_for_query(attr)
    }

    /// `Title`, `Text` and `Value` are what the box shows; every attribute
    /// stays in the properties too.
    fn attr(&mut self, attr: Attribute, value: AttrValue) {
        match attr {
            Attribute::Title => self.title = text_of(&value),
            Attribute::Text => self.quote = text_of(&value),
            // A new value is the text the editor opens with: it replaces whatever was typed.
            Attribute::Value => self.input = Input::with_text(&text_of(&value)),
            _ => {}
        }
        self.props.set(attr, value);
    }

    fn state(&self) -> State {
        State::None
    }

    fn perform(&mut self, cmd: Cmd) -> CmdResult {
        CmdResult::Invalid(cmd)
    }
}

impl AppComponent<Msg, NoUserEvent> for ComposerPane {
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        let Event::Keyboard(key) = ev else {
            return None;
        };
        match key.code {
            // The composer reports and stays as it is: the model closes it,
            // keeping the text as a draft.
            Key::Esc => Some(Msg::Cancel(self.input.text())),
            Key::Enter => match self.input.text() {
                text if text.trim().is_empty() => Some(Msg::Discard),
                text => Some(Msg::Submit(text)),
            },
            // Everything else edits the text: `q` and `?` are letters here.
            _ => {
                if let Some(key) = editor_key(*key) {
                    self.input.handle(key);
                }
                None
            }
        }
    }
}

/// The keys the editor knows, as crossterm spells them: `Input` takes
/// crossterm events, the component gets tuirealm's. Anything else doesn't
/// edit the text.
fn editor_key(key: KeyEvent) -> Option<EditorKey> {
    let code = match key.code {
        Key::Char(c) => KeyCode::Char(c),
        Key::Backspace => KeyCode::Backspace,
        Key::Delete => KeyCode::Delete,
        Key::Left => KeyCode::Left,
        Key::Right => KeyCode::Right,
        Key::Home => KeyCode::Home,
        Key::End => KeyCode::End,
        _ => return None,
    };
    let mut modifiers = EditorModifiers::NONE;
    if key.modifiers.contains(KeyModifiers::SHIFT) {
        modifiers |= EditorModifiers::SHIFT;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        modifiers |= EditorModifiers::CONTROL;
    }
    if key.modifiers.contains(KeyModifiers::ALT) {
        modifiers |= EditorModifiers::ALT;
    }
    Some(EditorKey::new(code, modifiers))
}

/// The text in an attribute, however the model spelled it: a `String`, a
/// `Text`, or a `Title`. Anything else is empty.
pub(super) fn text_of(value: &AttrValue) -> String {
    match value {
        AttrValue::String(text) => text.clone(),
        AttrValue::Text(text) => text.to_string(),
        AttrValue::Title(title) => title.content.to_string(),
        _ => String::new(),
    }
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

/// `text` cut to `width` chars, the last one an ellipsis when something
/// was cut.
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
    use tuirealm::ratatui::Terminal;
    use tuirealm::ratatui::backend::TestBackend;
    use tuirealm::ratatui::buffer::{Buffer, Cell};
    use tuirealm::ratatui::style::Modifier;
    use tuirealm::ratatui::text::Text;

    fn theme() -> Theme {
        Theme::resolve(&Palette::default()).unwrap()
    }

    /// A mounted composer after the model pushed what it shows.
    fn shown(title: &'static str, quote: &str, text: &str) -> ComposerPane {
        let mut pane = ComposerPane::new(theme());
        for (attr, value) in ComposerPane::attributes(title, quote, text) {
            pane.attr(attr, value);
        }
        pane
    }

    /// The text in the composer's editor.
    fn typed(pane: &ComposerPane) -> String {
        pane.input.text()
    }

    fn key(code: Key, modifiers: KeyModifiers) -> Event<NoUserEvent> {
        Event::Keyboard(KeyEvent::new(code, modifiers))
    }

    fn press(code: Key) -> Event<NoUserEvent> {
        key(code, KeyModifiers::NONE)
    }

    /// Draw `pane` on a `width` × `height` screen: the cells and the text by row.
    fn drawn(
        pane: &mut ComposerPane,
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

    /// Where the terminal cursor is after `pane` drew itself.
    fn cursor(pane: &mut ComposerPane, width: u16, height: u16) -> (u16, u16) {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| pane.view(f, f.area())).unwrap();
        let position = term.backend().cursor_position();
        (position.x, position.y)
    }

    /// The cell where `needle` starts on the first row that holds it.
    fn cell_of(buffer: &Buffer, rows: &[String], needle: &str) -> Cell {
        let y = rows.iter().position(|r| r.contains(needle)).unwrap();
        let x = rows[y][..rows[y].find(needle).unwrap()].chars().count() as u16;
        buffer[(x, y as u16)].clone()
    }

    #[test]
    fn a_fresh_composer_is_empty_and_commenting() {
        let pane = ComposerPane::new(theme());
        assert_eq!(
            (
                pane.title.as_str(),
                pane.quote.as_str(),
                typed(&pane).as_str()
            ),
            (ComposerPane::COMMENT, "", "")
        );
        assert_eq!(pane.hint(), ADDS);
    }

    #[test]
    fn the_pushed_attributes_become_the_box() {
        let mut pane = shown(ComposerPane::EDIT_REMARK, "para", "old note");
        assert_eq!(
            (
                pane.title.as_str(),
                pane.quote.as_str(),
                typed(&pane).as_str()
            ),
            (ComposerPane::EDIT_REMARK, "para", "old note")
        );
        assert_eq!(pane.hint(), SAVES);
        // They stay in the properties, and arrive however the model spells a text.
        assert_eq!(
            pane.query(Attribute::Value),
            Some(QueryResult::Owned(AttrValue::String(
                "old note".to_string()
            )))
        );
        pane.attr(
            Attribute::Title,
            AttrValue::Title(Title::from(ComposerPane::COMMENT_ON_ITEM)),
        );
        pane.attr(Attribute::Text, AttrValue::Text(Text::from("two")));
        assert_eq!(
            (pane.title.as_str(), pane.quote.as_str()),
            (ComposerPane::COMMENT_ON_ITEM, "two")
        );
        assert_eq!(pane.hint(), ADDS);
        // A later value is what the editor opens with: it replaces the text typed so far.
        pane.attr(Attribute::Value, AttrValue::String("draft".to_string()));
        assert_eq!(typed(&pane), "draft");
        // A value that is no text is empty, never a panic.
        pane.attr(Attribute::Value, AttrValue::Flag(true));
        assert_eq!(typed(&pane), "");
    }

    #[test]
    fn keys_become_messages() {
        let mut pane = shown(ComposerPane::COMMENT, "para", "check this");
        assert_eq!(
            pane.on(&press(Key::Esc)),
            Some(Msg::Cancel("check this".to_string()))
        );
        // The composer reports and stays as it is: the model closes it.
        assert_eq!(typed(&pane), "check this");
        assert_eq!(
            pane.on(&press(Key::Enter)),
            Some(Msg::Submit("check this".to_string()))
        );
        assert_eq!(typed(&pane), "check this");
        // Enter with nothing typed discards the comment.
        let mut pane = shown(ComposerPane::COMMENT, "para", "");
        assert_eq!(pane.on(&press(Key::Enter)), Some(Msg::Discard));
        // Blanks alone are nothing; around text they are part of it: the
        // text goes out as typed.
        let mut pane = ComposerPane::new(theme());
        for c in "   ".chars() {
            pane.on(&press(Key::Char(c)));
        }
        assert_eq!(pane.on(&press(Key::Enter)), Some(Msg::Discard));
        assert_eq!(
            pane.on(&press(Key::Esc)),
            Some(Msg::Cancel("   ".to_string()))
        );
        let mut pane = shown(ComposerPane::COMMENT, "para", "  hi  ");
        assert_eq!(
            pane.on(&press(Key::Enter)),
            Some(Msg::Submit("  hi  ".to_string()))
        );
        // Only keys reach the composer.
        assert_eq!(pane.on(&Event::Tick), None);
        assert_eq!(pane.on(&Event::WindowResize(80, 24)), None);
        assert_eq!(pane.state(), State::None);
    }

    #[test]
    fn typing_edits_the_text_and_reports_nothing() {
        let mut pane = shown(ComposerPane::COMMENT, "para", "");
        for c in "two words".chars() {
            assert_eq!(pane.on(&press(Key::Char(c))), None);
        }
        assert_eq!(typed(&pane), "two words");
        // Ctrl-W drops the word before the cursor: tuirealm's modifiers reach the editor.
        assert_eq!(pane.on(&key(Key::Char('w'), KeyModifiers::CONTROL)), None);
        assert_eq!(typed(&pane), "two ");
        assert_eq!(pane.on(&press(Key::Backspace)), None);
        assert_eq!(typed(&pane), "two");
        assert_eq!(pane.on(&press(Key::Home)), None);
        // An inserted letter leaves the cursor behind it.
        assert_eq!(pane.on(&press(Key::Char('a'))), None);
        assert_eq!(typed(&pane), "atwo");
        assert_eq!(pane.on(&press(Key::Right)), None);
        assert_eq!(pane.on(&press(Key::Left)), None);
        // Delete removes the character under the cursor.
        assert_eq!(pane.on(&press(Key::Delete)), None);
        assert_eq!(typed(&pane), "awo");
        assert_eq!(pane.on(&key(Key::Char('e'), KeyModifiers::CONTROL)), None);
        assert_eq!(pane.on(&press(Key::Backspace)), None);
        assert_eq!(typed(&pane), "aw");
        assert_eq!(pane.on(&key(Key::Char('u'), KeyModifiers::CONTROL)), None);
        assert_eq!(typed(&pane), "");
        assert_eq!(pane.on(&press(Key::End)), None);
        assert_eq!(pane.on(&key(Key::Char('a'), KeyModifiers::CONTROL)), None);
        // `q`, `?` and `>` are letters in here, and the keys the editor
        // doesn't know change nothing.
        for c in "q?> ".chars() {
            assert_eq!(pane.on(&press(Key::Char(c))), None);
        }
        for code in [
            Key::Tab,
            Key::Up,
            Key::Down,
            Key::PageDown,
            Key::Insert,
            Key::Function(1),
        ] {
            assert_eq!(pane.on(&press(code)), None, "{code:?}");
        }
        assert_eq!(typed(&pane), "q?> ");
    }

    #[test]
    fn renders_the_quote_the_text_and_the_hints() {
        let mut pane = shown(ComposerPane::COMMENT, "a paragraph", "check this");
        let (buffer, rows) = drawn(&mut pane, 60, 20);
        let all = rows.join("\n");
        assert!(all.contains(" comment "), "{all}");
        assert!(all.contains("│ a paragraph"), "quote missing: {all}");
        assert!(all.contains("› check this"), "input missing: {all}");
        assert!(all.contains("Enter adds ^^^ · Esc keeps draft"), "{all}");
        // The frame and the title are the dialog color; the gutter marks a remark.
        let corner = cell_of(&buffer, &rows, "┏");
        assert_eq!(corner.fg, pane.theme.dialog.fg.unwrap());
        let title = cell_of(&buffer, &rows, " comment ");
        assert!(title.modifier.contains(Modifier::BOLD));
        assert_eq!(title.fg, pane.theme.dialog.fg.unwrap());
        let gutter = cell_of(&buffer, &rows, "› ");
        assert_eq!(gutter.fg, pane.theme.remark.fg.unwrap());
    }

    #[test]
    fn the_title_decides_the_hint() {
        for (title, hint) in [
            (ComposerPane::COMMENT, ADDS),
            (ComposerPane::COMMENT_ON_ITEM, ADDS),
            (ComposerPane::TASK_COMMENT, ADDS_COMMENT),
            (ComposerPane::EDIT_REMARK, SAVES),
        ] {
            let mut pane = shown(title, "para", "x");
            assert_eq!(pane.hint(), hint);
            let (_, rows) = drawn(&mut pane, 60, 20);
            let all = rows.join("\n");
            assert!(all.contains(title), "{all}");
            assert!(all.contains(hint.trim()), "{all}");
        }
    }

    #[test]
    fn the_box_is_wide_and_padded_inside_its_border() {
        let mut pane =
            shown(ComposerPane::EDIT_REMARK, "a paragraph", &"x".repeat(300));
        let (_, rows) = drawn(&mut pane, 120, 30);
        let row = rows
            .iter()
            .find(|r| r.contains("› x"))
            .expect("an input row");
        // The view pane's frame is thick too: take the borders nearest the input gutter.
        let cells: Vec<char> = row.chars().collect();
        let gutter = cells.iter().position(|&c| c == '›').unwrap();
        let left = cells[..gutter].iter().rposition(|&c| c == '┃').unwrap();
        let right =
            gutter + cells[gutter..].iter().position(|&c| c == '┃').unwrap();
        assert_eq!(right - left + 1, 80, "modal width");
        // One blank column on each side, and the text fills up to it.
        assert_eq!((cells[left + 1], cells[right - 1]), (' ', ' '));
        assert_eq!(cells[right - 2], 'x');
        assert!(rows.iter().any(|r| r.contains("edit remark")));
    }

    #[test]
    fn a_long_quote_is_cut_to_four_rows() {
        let quote = "alpha ".repeat(100);
        let mut pane = shown(ComposerPane::COMMENT, &quote, "");
        let (_, rows) = drawn(&mut pane, 100, 30);
        // The box is 80 wide at column 10: 74 characters to a row, four rows of quote, then the rule.
        let quote_rows: Vec<&String> =
            rows.iter().filter(|r| r.contains("│")).collect();
        assert_eq!(quote_rows.len(), 4, "{rows:#?}");
        assert!(rows[8].contains("│ alpha"));
        // Three full rows, then 73 characters and the ellipsis.
        assert!(
            rows[11].contains(&format!("{}a…", "alpha ".repeat(12))),
            "{}",
            rows[11]
        );
        // The rule closes the quote, and the input follows it.
        assert!(rows[12].contains("┃ ─"), "{}", rows[12]);
        assert!(rows[13].contains("› "), "the input follows the rule");
    }

    #[test]
    fn the_input_wraps_and_scrolls_to_the_cursor() {
        // 74 characters to a row; the quote takes one, so eleven input rows are visible.
        let fits = "x".repeat(74 * 11 - 1);
        let mut pane = shown(ComposerPane::COMMENT, "para", &fits);
        let (_, rows) = drawn(&mut pane, 100, 30);
        assert!(rows[10].contains("› "), "the first row carries the gutter");
        assert!(!rows[11].contains("› "), "the others don't");
        // The cursor sits behind the last character: input row 10, column 73.
        assert_eq!(cursor(&mut pane, 100, 30), (12 + 2 + 73, 20));
        // Fifteen rows: the input scrolls up by four, so the gutter's row is gone
        // and the cursor stays on the last row, which is still on screen.
        let scrolls = "x".repeat(74 * 15 - 10);
        let mut pane = shown(ComposerPane::COMMENT, "para", &scrolls);
        let (_, rows) = drawn(&mut pane, 100, 30);
        assert!(!rows.iter().any(|r| r.contains("› ")), "{rows:#?}");
        assert!(rows[20].contains("xxx"));
        assert_eq!(cursor(&mut pane, 100, 30), (12 + 2 + 64, 20));
    }

    #[test]
    fn a_tiny_screen_gets_the_box_and_nothing_else() {
        let mut pane = shown(ComposerPane::COMMENT, "para", "typed");
        // Too narrow for the gutter, and too flat for a quote, a rule and an input.
        let (_, rows) = drawn(&mut pane, 8, 30);
        assert!(rows.iter().all(|r| !r.contains("› ")));
        let (_, rows) = drawn(&mut pane, 80, 4);
        assert!(rows[0].contains(" comment "), "{rows:#?}");
        assert!(rows.iter().all(|r| !r.contains("› ")));
    }

    #[test]
    fn helpers_wrap_and_cut_by_character() {
        assert_eq!(wrap_chars("", 4), vec![""]);
        assert_eq!(wrap_chars("abcdefghij", 4), vec!["abcd", "efgh", "ij"]);
        assert_eq!(
            wrap_chars("ab", 0),
            vec!["a", "b"],
            "a zero width still makes progress"
        );
        assert_eq!(truncate("abcdefgh", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
        assert_eq!(truncate("abc", 1), "…");
    }
}

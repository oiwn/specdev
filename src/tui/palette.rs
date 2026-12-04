//! The command palette popup: one search line over the commands the TUI can
//! run. The model mounts it over the panes; Enter reports the highlighted
//! entry's message, and the model closes the box before applying it.

use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, Key, KeyEvent, KeyModifiers, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::crossterm::event::{
    KeyCode, KeyEvent as EditorKey, KeyModifiers as EditorModifiers,
};
use tuirealm::ratatui::layout::Rect;
use tuirealm::ratatui::style::Style;
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use tuirealm::state::State;

use super::app::Msg;
use super::confirm::centered;
use super::input::Input;
use super::theme::Theme;

/// One command: what the palette shows and the message it runs.
struct Entry {
    title: &'static str,
    hint: &'static str,
    msg: Msg,
}

/// Every command, in display order.
const ENTRIES: &[Entry] = &[
    Entry {
        title: "Switch theme",
        hint: "color themes",
        msg: Msg::ShowThemes,
    },
    Entry {
        title: "Statistics",
        hint: "project overview",
        msg: Msg::ShowStats,
    },
];

pub struct CommandPalette {
    props: Props,
    theme: Theme,
    input: Input,
    /// Indices into `ENTRIES` whose titles match the query, in table order.
    matches: Vec<usize>,
    /// The row under the cursor within `matches`.
    cursor: usize,
}

impl CommandPalette {
    pub fn new(theme: Theme) -> Self {
        Self {
            props: Props::default(),
            theme,
            input: Input::default(),
            matches: (0..ENTRIES.len()).collect(),
            cursor: 0,
        }
    }

    /// Case-insensitive substring search on the title; the highlight returns
    /// to the first match whenever the query changes.
    fn refilter(&mut self) {
        let query = self.input.text().to_lowercase();
        self.matches = ENTRIES
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.title.to_lowercase().contains(&query))
            .map(|(index, _)| index)
            .collect();
        self.cursor = 0;
    }

    fn selected(&self) -> Option<&Entry> {
        self.matches.get(self.cursor).map(|&index| &ENTRIES[index])
    }

    /// Move by `delta`, wrapping at the ends; nothing moves over no matches.
    fn move_cursor(&mut self, delta: isize) {
        let len = self.matches.len() as isize;
        if len > 0 {
            self.cursor = (self.cursor as isize + delta).rem_euclid(len) as usize;
        }
    }

    /// The rows: the search line, a blank, the matches (or the empty notice),
    /// a blank, and the keys.
    fn lines(&self) -> Vec<Line<'static>> {
        let mut lines = vec![Line::from(vec![
            Span::styled("› ", self.theme.selection),
            Span::raw(self.input.text()),
        ])];
        lines.push(Line::raw(""));
        if self.matches.is_empty() {
            lines.push(Line::styled("no matching command", self.theme.muted));
        } else {
            for (row, &index) in self.matches.iter().enumerate() {
                let entry = &ENTRIES[index];
                let selected = row == self.cursor;
                let pointer = if selected { "▶ " } else { "  " };
                let title = if selected {
                    self.theme.selection
                } else {
                    Style::new()
                };
                let mut spans = vec![
                    Span::styled(pointer, self.theme.selection),
                    Span::styled(entry.title, title),
                ];
                if !entry.hint.is_empty() {
                    spans.push(Span::raw("  "));
                    spans.push(Span::styled(entry.hint, self.theme.muted));
                }
                lines.push(Line::from(spans));
            }
        }
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            "↑↓ or Ctrl-N/P choose · Enter run · Esc close",
            self.theme.muted.dim(),
        ));
        lines
    }
}

impl Component for CommandPalette {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let visible = self.matches.len().max(1) as u16;
        let popup = centered(area, 60, visible + 6);
        let block = Block::bordered()
            .border_type(BorderType::Thick)
            .border_style(self.theme.dialog)
            .title(" commands ")
            .title_style(self.theme.heading);
        let inner = block.inner(popup);
        f.render_widget(Clear, popup);
        f.render_widget(Paragraph::new(self.lines()).block(block), popup);
        // The search cursor sits behind the typed query.
        let x = (inner.x + 2 + self.input.cursor() as u16)
            .min(inner.right().saturating_sub(1));
        f.set_cursor_position((x, inner.y));
    }

    fn query<'a>(&'a self, attr: Attribute) -> Option<QueryResult<'a>> {
        self.props.get_for_query(attr)
    }

    fn attr(&mut self, attr: Attribute, value: AttrValue) {
        self.props.set(attr, value);
    }

    fn state(&self) -> State {
        State::None
    }

    fn perform(&mut self, cmd: Cmd) -> CmdResult {
        CmdResult::Invalid(cmd)
    }
}

impl AppComponent<Msg, NoUserEvent> for CommandPalette {
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        let Event::Keyboard(key) = ev else {
            return None;
        };
        match (key.code, key.modifiers) {
            (Key::Esc, _) => Some(Msg::ClosePalette),
            (Key::Enter, _) => self.selected().map(|entry| entry.msg.clone()),
            (Key::Up, _) | (Key::Char('p'), KeyModifiers::CONTROL) => {
                self.move_cursor(-1);
                None
            }
            (Key::Down, _) | (Key::Char('n'), KeyModifiers::CONTROL) => {
                self.move_cursor(1);
                None
            }
            _ => {
                if let Some(key) = editor_key(*key) {
                    let before = self.input.text();
                    self.input.handle(key);
                    if self.input.text() != before {
                        self.refilter();
                    }
                }
                None
            }
        }
    }
}

/// The keys the editor knows, as crossterm spells them: `Input` takes
/// crossterm events, the component gets tuirealm's.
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

#[cfg(test)]
mod tests {
    use super::*;
    use tuirealm::ratatui::Terminal;
    use tuirealm::ratatui::backend::TestBackend;

    fn theme() -> Theme {
        Theme::resolve(&super::super::themes::default_palette()).unwrap()
    }

    fn press(code: Key) -> Event<NoUserEvent> {
        Event::Keyboard(KeyEvent::from(code))
    }

    fn ctrl(c: char) -> Event<NoUserEvent> {
        Event::Keyboard(KeyEvent::new(Key::Char(c), KeyModifiers::CONTROL))
    }

    fn type_text(palette: &mut CommandPalette, text: &str) {
        for c in text.chars() {
            palette.on(&press(Key::Char(c)));
        }
    }

    fn titles(palette: &CommandPalette) -> Vec<&'static str> {
        palette
            .matches
            .iter()
            .map(|&index| ENTRIES[index].title)
            .collect()
    }

    fn selected(palette: &CommandPalette) -> &'static str {
        palette.selected().map_or("", |entry| entry.title)
    }

    #[test]
    fn filters_case_insensitively_and_resets_the_highlight() {
        let mut palette = CommandPalette::new(theme());
        assert_eq!(titles(&palette), ["Switch theme", "Statistics"]);
        assert_eq!(selected(&palette), "Switch theme");

        palette.on(&press(Key::Down));
        assert_eq!(selected(&palette), "Statistics");
        type_text(&mut palette, "THEME");
        assert_eq!(titles(&palette), ["Switch theme"]);
        assert_eq!(selected(&palette), "Switch theme", "the highlight resets");

        type_text(&mut palette, "zzz");
        assert!(titles(&palette).is_empty());
        assert_eq!(selected(&palette), "");
    }

    #[test]
    fn arrows_and_ctrl_n_p_move_and_wrap() {
        let mut palette = CommandPalette::new(theme());
        assert_eq!(palette.on(&press(Key::Down)), None);
        assert_eq!(selected(&palette), "Statistics");
        assert_eq!(palette.on(&ctrl('p')), None);
        assert_eq!(selected(&palette), "Switch theme");
        assert_eq!(palette.on(&ctrl('n')), None);
        assert_eq!(selected(&palette), "Statistics");
        assert_eq!(palette.on(&press(Key::Down)), None);
        assert_eq!(selected(&palette), "Switch theme", "wraps at the end");
        assert_eq!(palette.on(&press(Key::Up)), None);
        assert_eq!(selected(&palette), "Statistics", "wraps at the start");
    }

    #[test]
    fn enter_returns_the_entry_message_and_esc_closes() {
        let mut palette = CommandPalette::new(theme());
        assert_eq!(palette.on(&press(Key::Enter)), Some(Msg::ShowThemes));
        palette.on(&press(Key::Down));
        assert_eq!(palette.on(&press(Key::Enter)), Some(Msg::ShowStats));
        assert_eq!(palette.on(&press(Key::Esc)), Some(Msg::ClosePalette));

        type_text(&mut palette, "zzz");
        assert_eq!(palette.on(&press(Key::Enter)), None, "nothing to run");
    }

    #[test]
    fn typing_edits_the_query_and_an_empty_result_says_so() {
        let mut palette = CommandPalette::new(theme());
        type_text(&mut palette, "stat");
        assert_eq!(palette.input.text(), "stat");
        assert_eq!(selected(&palette), "Statistics");
        palette.on(&press(Key::Backspace));
        palette.on(&press(Key::Backspace));
        palette.on(&press(Key::Backspace));
        palette.on(&press(Key::Backspace));
        assert_eq!(palette.input.text(), "");
        assert_eq!(titles(&palette), ["Switch theme", "Statistics"]);

        type_text(&mut palette, "zzz");
        let mut term = Terminal::new(TestBackend::new(80, 20)).unwrap();
        term.draw(|f| palette.view(f, f.area())).unwrap();
        let buffer = term.backend().buffer();
        let text: String = (0..20)
            .map(|y| (0..80).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("┏ commands "), "{text}");
        assert!(text.contains("› zzz"), "{text}");
        assert!(text.contains("no matching command"), "{text}");
        assert!(text.contains("Enter run"), "{text}");
    }
}

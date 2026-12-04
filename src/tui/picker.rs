//! The theme picker popup: the built-in themes, with a live preview.
//!
//! The model mounts it over the panes with the current theme. Moving the
//! cursor asks the model to preview that theme; Enter keeps it and saves it,
//! Esc puts the previous one back. The box keeps the look of the theme it was
//! opened with, so the list itself stays stable while the panes change.

use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, Key, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::layout::Rect;
use tuirealm::ratatui::style::Style;
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use tuirealm::state::State;

use super::app::Msg;
use super::confirm::centered;
use super::theme::Theme;
use super::themes::BUILTIN;

pub struct ThemePicker {
    props: Props,
    theme: Theme,
    /// The theme in `tui.toml` when the picker opened; `Esc` restores it and
    /// the list marks it.
    current: String,
    /// The row under the cursor.
    cursor: usize,
}

impl ThemePicker {
    /// Open on `current` (or the first theme when it is unknown).
    pub fn new(current: &str, theme: Theme) -> Self {
        let cursor = BUILTIN
            .iter()
            .position(|(name, _)| *name == current)
            .unwrap_or(0);
        Self {
            props: Props::default(),
            theme,
            current: current.to_string(),
            cursor,
        }
    }

    fn selected(&self) -> &'static str {
        BUILTIN[self.cursor].0
    }

    /// Move by `delta`, wrapping at the ends, and ask for a preview.
    fn move_cursor(&mut self, delta: isize) -> Option<Msg> {
        let len = BUILTIN.len() as isize;
        self.cursor = (self.cursor as isize + delta).rem_euclid(len) as usize;
        Some(Msg::PreviewTheme(self.selected().to_string()))
    }

    /// The rows: a blank, one line per theme with the cursor and the current
    /// choice marked, a blank, and the keys.
    fn lines(&self) -> Vec<Line<'static>> {
        let mut lines = vec![Line::raw("")];
        for (i, (name, _)) in BUILTIN.iter().enumerate() {
            let selected = i == self.cursor;
            let pointer = if selected { "▶ " } else { "  " };
            let mut spans = vec![
                Span::styled(pointer, self.theme.selection),
                Span::styled(
                    (*name).to_string(),
                    if selected {
                        self.theme.selection
                    } else {
                        Style::new()
                    },
                ),
            ];
            if *name == self.current {
                spans.push(Span::styled("  (current)", self.theme.muted));
            }
            lines.push(Line::from(spans));
        }
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            "↑↓ or j/k choose · Enter keep · Esc restore",
            self.theme.muted.dim(),
        ));
        lines
    }
}

impl Component for ThemePicker {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let height = BUILTIN.len() as u16 + 5;
        let popup = centered(area, 48, height);
        let block = Block::bordered()
            .border_type(BorderType::Thick)
            .border_style(self.theme.dialog)
            .title(" theme ")
            .title_style(self.theme.heading);
        f.render_widget(Clear, popup);
        f.render_widget(Paragraph::new(self.lines()).block(block), popup);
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

impl AppComponent<Msg, NoUserEvent> for ThemePicker {
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        let Event::Keyboard(key) = ev else {
            return None;
        };
        match key.code {
            Key::Up | Key::Char('k') => self.move_cursor(-1),
            Key::Down | Key::Char('j') => self.move_cursor(1),
            Key::Enter => Some(Msg::KeepTheme(self.selected().to_string())),
            Key::Esc => Some(Msg::CancelTheme),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tuirealm::event::KeyEvent;
    use tuirealm::ratatui::Terminal;
    use tuirealm::ratatui::backend::TestBackend;

    fn theme() -> Theme {
        Theme::resolve(&super::super::themes::default_palette()).unwrap()
    }

    fn press(code: Key) -> Event<NoUserEvent> {
        Event::Keyboard(KeyEvent::from(code))
    }

    fn preview(name: &str) -> Option<Msg> {
        Some(Msg::PreviewTheme(name.to_string()))
    }

    #[test]
    fn opens_on_the_current_theme() {
        let picker = ThemePicker::new("calm", theme());
        assert_eq!(picker.selected(), "calm");
        assert_eq!(picker.cursor, 3);

        // An unknown name, as a hand-edited file might hold, starts at the top.
        let picker = ThemePicker::new("solarized", theme());
        assert_eq!(picker.selected(), "default");
        assert_eq!(picker.cursor, 0);
    }

    #[test]
    fn arrows_and_jk_move_with_a_preview_and_wrap() {
        let mut picker = ThemePicker::new("default", theme());
        assert_eq!(picker.on(&press(Key::Down)), preview("light"));
        assert_eq!(picker.on(&press(Key::Char('j'))), preview("high-contrast"));
        assert_eq!(picker.on(&press(Key::Char('k'))), preview("light"));
        assert_eq!(picker.on(&press(Key::Up)), preview("default"));
        // Up from the first row goes to the last.
        assert_eq!(picker.on(&press(Key::Up)), preview("calm"));
        // Down from the last row comes back to the first.
        assert_eq!(picker.on(&press(Key::Down)), preview("default"));
    }

    #[test]
    fn enter_keeps_the_row_and_esc_cancels() {
        let mut picker = ThemePicker::new("default", theme());
        assert_eq!(
            picker.on(&press(Key::Enter)),
            Some(Msg::KeepTheme("default".to_string()))
        );
        picker.on(&press(Key::Down));
        assert_eq!(
            picker.on(&press(Key::Enter)),
            Some(Msg::KeepTheme("light".to_string()))
        );
        assert_eq!(picker.on(&press(Key::Esc)), Some(Msg::CancelTheme));
    }

    #[test]
    fn other_events_do_nothing() {
        let mut picker = ThemePicker::new("default", theme());
        for code in [
            Key::Char('q'),
            Key::Char('t'),
            Key::Tab,
            Key::Left,
            Key::Right,
            Key::PageDown,
        ] {
            assert_eq!(picker.on(&press(code)), None, "{code:?}");
        }
        assert_eq!(picker.on(&Event::Tick), None);
        assert_eq!(picker.state(), State::None);
    }

    #[test]
    fn renders_every_theme_with_the_cursor_and_current_marked() {
        let mut picker = ThemePicker::new("light", theme());
        picker.on(&press(Key::Down));
        let mut term = Terminal::new(TestBackend::new(80, 20)).unwrap();
        term.draw(|f| picker.view(f, f.area())).unwrap();
        let buffer = term.backend().buffer();
        let text: String = (0..20)
            .map(|y| (0..80).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("┏ theme "), "{text}");
        for name in ["default", "light", "high-contrast", "calm"] {
            assert!(text.contains(name), "`{name}` missing: {text}");
        }
        assert!(text.contains("light  (current)"), "{text}");
        assert!(text.contains("▶ high-contrast"), "{text}");
    }
}

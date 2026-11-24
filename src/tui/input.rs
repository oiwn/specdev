//! The comment composer's one-line editor. Single line by construction:
//! typing can only insert `char`s, so no newlines, no lists, no structure —
//! exactly the remark format.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Default)]
pub struct Input {
    chars: Vec<char>,
    cursor: usize,
}

impl Input {
    /// An editor holding `text`, cursor at the end (editing a remark).
    pub fn with_text(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        Self {
            cursor: chars.len(),
            chars,
        }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// Cursor position in characters (the render turns it into a column).
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn handle(&mut self, key: KeyEvent) {
        match (key.code, key.modifiers) {
            (KeyCode::Char(c), m) if !m.contains(KeyModifiers::CONTROL) => {
                self.chars.insert(self.cursor, c);
                self.cursor += 1;
            }
            (KeyCode::Backspace, _) => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.chars.remove(self.cursor);
                }
            }
            (KeyCode::Delete, _) => {
                if self.cursor < self.chars.len() {
                    self.chars.remove(self.cursor);
                }
            }
            (KeyCode::Left, _) => self.cursor = self.cursor.saturating_sub(1),
            (KeyCode::Right, _) => {
                if self.cursor < self.chars.len() {
                    self.cursor += 1;
                }
            }
            (KeyCode::Home, _) | (KeyCode::Char('a'), KeyModifiers::CONTROL) => {
                self.cursor = 0;
            }
            (KeyCode::End, _) | (KeyCode::Char('e'), KeyModifiers::CONTROL) => {
                self.cursor = self.chars.len();
            }
            (KeyCode::Char('u'), KeyModifiers::CONTROL) => {
                self.chars.drain(..self.cursor);
                self.cursor = 0;
            }
            (KeyCode::Char('w'), KeyModifiers::CONTROL) => {
                while self.cursor > 0 && self.chars[self.cursor - 1].is_whitespace()
                {
                    self.cursor -= 1;
                    self.chars.remove(self.cursor);
                }
                while self.cursor > 0
                    && !self.chars[self.cursor - 1].is_whitespace()
                {
                    self.cursor -= 1;
                    self.chars.remove(self.cursor);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn typing_and_cursor_movement() {
        let mut input = Input::default();
        for c in "hello worlds".chars() {
            input.handle(key(KeyCode::Char(c)));
        }
        assert_eq!(input.text(), "hello worlds");
        assert_eq!(input.cursor(), 12);
        input.handle(key(KeyCode::Home));
        input.handle(key(KeyCode::Right));
        assert_eq!(input.cursor(), 1);
        input.handle(key(KeyCode::Char('X')));
        assert_eq!(input.text(), "hXello worlds");
        input.handle(key(KeyCode::End));
        input.handle(key(KeyCode::Backspace));
        assert_eq!(input.text(), "hXello world");
        assert_eq!(input.cursor(), 12);
    }

    #[test]
    fn edit_words() {
        let mut input = Input::default();
        for c in "two words".chars() {
            input.handle(key(KeyCode::Char(c)));
        }
        input.handle(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
        assert_eq!(input.text(), "two ");
        input.handle(key(KeyCode::Backspace));
        assert_eq!(input.text(), "two");
        input.handle(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(input.text(), "");
        assert_eq!(input.cursor(), 0);
    }

    #[test]
    fn no_newline_can_be_inserted() {
        let mut input = Input::default();
        // Enter never reaches `handle` (the app submits), but even a direct
        // call has nothing newline-ish to insert.
        input.handle(key(KeyCode::Tab));
        input.handle(key(KeyCode::Char('a')));
        assert_eq!(input.text(), "a");
    }
}

//! Confirmation for delete, approve and quit.
//!
//! The model mounts the popup with a question and umounts it once it is
//! answered. It pushes the box through attributes
//! (`ConfirmPopup::attributes` builds them from the `Pending`): `Title` is
//! the box title, `Text` the question. `y`, `n` and Esc answer. Ctrl-C and
//! Ctrl-D quit at once; every other key is swallowed, so the panes behind
//! the box stay put and the question waits. What was asked stays with the
//! model: `Confirmed` only says how it was answered.

use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, Key, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult, Title};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::layout::{Alignment, Rect};
use tuirealm::ratatui::style::Style;
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph};
use tuirealm::state::State;

use super::app::{Msg, quit_now};
use super::composer::text_of;
use super::doc::remark_text;
use super::theme::Theme;
use super::{Pending, short};

pub struct ConfirmPopup {
    props: Props,
    theme: Theme,
    /// The box title: " quit " or " delete remark ".
    title: String,
    /// The question, centered in the box.
    question: String,
}

impl ConfirmPopup {
    pub fn new(theme: Theme) -> Self {
        Self {
            props: Props::default(),
            theme,
            title: String::new(),
            question: String::new(),
        }
    }

    /// What the model pushes before the popup gets the focus: the box
    /// title and the question, for what is being asked.
    pub fn attributes(pending: &Pending) -> [(Attribute, AttrValue); 2] {
        [
            (
                Attribute::Title,
                AttrValue::Title(Title::from(title(pending))),
            ),
            (Attribute::Text, AttrValue::String(question(pending))),
        ]
    }

    /// The notice bar while the question is up: what is asked, and the keys
    /// that answer it (the bar shows the hint behind the notice).
    pub fn bar(pending: &Pending) -> (String, &'static str) {
        match pending {
            Pending::Quit => ("quit? y / n".to_string(), "y quit · n or Esc stays"),
            Pending::Delete(_, original)
            | Pending::DeleteStored { original, .. } => (
                format!("delete \"^^^ {}\"?", short(remark_text(original))),
                DELETE_KEYS,
            ),
            Pending::Approve { id, .. } => (
                format!("approve {id}?"),
                "y approve · n or Esc leaves it a draft",
            ),
            Pending::DeleteTask { id, slug, .. } => {
                (format!("delete task {id} {slug}?"), DELETE_KEYS)
            }
        }
    }
}

const DELETE_KEYS: &str = "y delete · n or Esc keeps it";

impl Component for ConfirmPopup {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let theme = &self.theme;
        let deleting_task = self.title == " delete task ";
        let approving = self.title == " approve draft ";
        // The approval explains itself in one long sentence: the box is as
        // wide as its longest line, where the others keep a fixed width.
        let width = if approving {
            longest_line(&self.question) as u16 + 4
        } else if deleting_task {
            56
        } else {
            40
        };
        // Borders and padding; on a screen narrower than the box, a line
        // that no longer fits wraps at its words rather than being cut.
        let inner_width = width.min(area.width).saturating_sub(4) as usize;
        let question: Vec<String> = self
            .question
            .lines()
            .flat_map(|line| wrap_words(line, inner_width))
            .collect();
        let height = question.len() as u16 + 4;
        let popup = centered(area, width, height);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme.dialog)
            .padding(Padding::horizontal(1))
            .title(self.title.as_str())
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
        let yes_style = if deleting_task {
            theme.task_blocked
        } else {
            theme.checkbox_done
        };
        keys.extend(key("y", " yes", yes_style));
        keys.push(Span::raw("   "));
        keys.extend(key("n", " no", theme.remark));
        keys.push(Span::raw("   "));
        keys.push(Span::styled("esc cancel", theme.muted));
        let mut text: Vec<Line> = question
            .into_iter()
            .map(|line| Line::styled(line, theme.heading))
            .collect();
        text.push(Line::raw(""));
        text.push(Line::from(keys));
        f.render_widget(Paragraph::new(text).alignment(Alignment::Center), inner);
    }

    fn query<'a>(&'a self, attr: Attribute) -> Option<QueryResult<'a>> {
        self.props.get_for_query(attr)
    }

    /// `Title` and `Text` are the box; every attribute stays in the
    /// properties too.
    fn attr(&mut self, attr: Attribute, value: AttrValue) {
        match attr {
            Attribute::Title => self.title = text_of(&value),
            Attribute::Text => self.question = text_of(&value),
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

impl AppComponent<Msg, NoUserEvent> for ConfirmPopup {
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        let Event::Keyboard(key) = ev else {
            return None;
        };
        // Ctrl-C and Ctrl-D cut through the question.
        if let Some(msg) = quit_now(*key) {
            return Some(msg);
        }
        match key.code {
            Key::Char('y') => Some(Msg::Confirmed(true)),
            Key::Char('n') | Key::Esc => Some(Msg::Confirmed(false)),
            // While the box is open only its keys count: the panes behind
            // it stay put, and the question waits.
            _ => None,
        }
    }
}

/// The box title for what is being asked.
fn title(pending: &Pending) -> String {
    match pending {
        Pending::Quit => " quit ".to_string(),
        Pending::Delete(..) | Pending::DeleteStored { .. } => {
            " delete remark ".to_string()
        }
        Pending::Approve { .. } => " approve draft ".to_string(),
        Pending::DeleteTask { .. } => " delete task ".to_string(),
    }
}

/// The question in the box.
fn question(pending: &Pending) -> String {
    match pending {
        Pending::Quit => "Quit specdev tui?".to_string(),
        Pending::Delete(_, original) | Pending::DeleteStored { original, .. } => {
            format!("Delete \"^^^ {}\"?", short(remark_text(original)))
        }
        Pending::Approve { id, title, .. } => {
            format!(
                "Approve {id}?\n{}\nRecords your approval. The agent may then move it draft → ready and start the work.\nOpen ^^^ remarks still block that move.",
                short(title)
            )
        }
        Pending::DeleteTask {
            id, slug, title, ..
        } => format!(
            "Delete task {id} {slug}?\n{}\nIts timeline and links go too; this can't be undone.",
            short(title)
        ),
    }
}

/// A centered box of a fixed width and height, clipped to `area`.
pub(super) fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width: w,
        height: height.min(area.height),
    }
}

/// Columns of the longest line of `text`.
fn longest_line(text: &str) -> usize {
    text.lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0)
}

/// `line` in rows of at most `width` columns, broken at its spaces. A word
/// too long for a row gets one of its own, where the box cuts it; a line
/// that fits is returned as it is.
fn wrap_words(line: &str, width: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    for word in line.split(' ') {
        if !row.is_empty() && row.chars().count() + 1 + word.chars().count() > width
        {
            rows.push(std::mem::take(&mut row));
        }
        if !row.is_empty() {
            row.push(' ');
        }
        row.push_str(word);
    }
    rows.push(row);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Palette;
    use tuirealm::event::{KeyEvent, KeyModifiers};
    use tuirealm::ratatui::Terminal;
    use tuirealm::ratatui::backend::TestBackend;
    use tuirealm::ratatui::buffer::{Buffer, Cell};
    use tuirealm::ratatui::style::Modifier;
    use tuirealm::ratatui::text::Text;

    fn theme() -> Theme {
        Theme::resolve(&Palette::default()).unwrap()
    }

    fn delete_task() -> Pending {
        Pending::DeleteTask {
            id: "k7f3".into(),
            slug: "finished-work".into(),
            version: 3,
            title: format!("Finished work {}", "x".repeat(40)),
        }
    }

    fn approve() -> Pending {
        Pending::Approve {
            id: "k7f3".into(),
            version: 3,
            title: "Show stored tasks".into(),
        }
    }

    const EXPLANATION: &str = "Records your approval. The agent may then move it draft → ready and start the work.";

    /// A mounted popup after the model pushed the question.
    fn shown(pending: &Pending) -> ConfirmPopup {
        let mut popup = ConfirmPopup::new(theme());
        for (attr, value) in ConfirmPopup::attributes(pending) {
            popup.attr(attr, value);
        }
        popup
    }

    fn key(code: Key, modifiers: KeyModifiers) -> Event<NoUserEvent> {
        Event::Keyboard(KeyEvent::new(code, modifiers))
    }

    fn press(code: Key) -> Event<NoUserEvent> {
        key(code, KeyModifiers::NONE)
    }

    /// Draw `popup` on a `width` × `height` screen: the cells and the text by row.
    fn drawn(
        popup: &mut ConfirmPopup,
        width: u16,
        height: u16,
    ) -> (Buffer, Vec<String>) {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| popup.view(f, f.area())).unwrap();
        let buffer = term.backend().buffer().clone();
        let rows = (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        (buffer, rows)
    }

    /// The cell where `needle` starts on the first row that holds it.
    fn cell_of(buffer: &Buffer, rows: &[String], needle: &str) -> Cell {
        let y = rows.iter().position(|r| r.contains(needle)).unwrap();
        let x = rows[y][..rows[y].find(needle).unwrap()].chars().count() as u16;
        buffer[(x, y as u16)].clone()
    }

    #[test]
    fn the_pushed_attributes_become_the_box() {
        let quit = shown(&Pending::Quit);
        assert_eq!(
            (quit.title.as_str(), quit.question.as_str()),
            (" quit ", "Quit specdev tui?")
        );
        let delete = shown(&Pending::Delete(3, "  ^^^ second".to_string()));
        assert_eq!(
            (delete.title.as_str(), delete.question.as_str()),
            (" delete remark ", "Delete \"^^^ second\"?")
        );
        // They stay in the properties.
        assert_eq!(
            delete.query(Attribute::Title),
            Some(QueryResult::Owned(AttrValue::Title(Title::from(
                " delete remark "
            ))))
        );
        // They arrive however the model spells a text.
        let mut popup = ConfirmPopup::new(theme());
        popup.attr(Attribute::Title, AttrValue::String(" quit ".to_string()));
        popup.attr(Attribute::Text, AttrValue::Text(Text::from("Quit?")));
        assert_eq!(
            (popup.title.as_str(), popup.question.as_str()),
            (" quit ", "Quit?")
        );
        // A value that is no text is empty, never a panic.
        popup.attr(Attribute::Text, AttrValue::Flag(true));
        assert_eq!(popup.question, "");
    }

    #[test]
    fn a_long_remark_is_shortened_in_the_question() {
        let pending = Pending::Delete(3, format!("  ^^^ {}", "x".repeat(50)));
        assert_eq!(
            ConfirmPopup::attributes(&pending)[1].1,
            AttrValue::String(format!("Delete \"^^^ {}…\"?", "x".repeat(40)))
        );
    }

    #[test]
    fn the_bar_names_the_question_and_its_keys() {
        assert_eq!(
            ConfirmPopup::bar(&Pending::Quit),
            ("quit? y / n".to_string(), "y quit · n or Esc stays")
        );
        assert_eq!(
            ConfirmPopup::bar(&Pending::Delete(3, "  ^^^ second".to_string())),
            (
                "delete \"^^^ second\"?".to_string(),
                "y delete · n or Esc keeps it"
            )
        );
        assert_eq!(
            ConfirmPopup::bar(&delete_task()),
            ("delete task k7f3 finished-work?".to_string(), DELETE_KEYS)
        );
        assert_eq!(
            ConfirmPopup::bar(&approve()),
            (
                "approve k7f3?".to_string(),
                "y approve · n or Esc leaves it a draft"
            )
        );
    }

    #[test]
    fn keys_become_messages() {
        let mut popup = shown(&Pending::Quit);
        assert_eq!(popup.on(&press(Key::Char('y'))), Some(Msg::Confirmed(true)));
        assert_eq!(
            popup.on(&press(Key::Char('n'))),
            Some(Msg::Confirmed(false))
        );
        assert_eq!(popup.on(&press(Key::Esc)), Some(Msg::Confirmed(false)));
        // While the box is open only its keys count: the panes behind it
        // stay put, and the question waits. Not even the uppercase answers.
        for code in [
            Key::Char('j'),
            Key::Char('k'),
            Key::Char('q'),
            Key::Char('d'),
            Key::Char('?'),
            Key::Char('Y'),
            Key::Char('N'),
            Key::Tab,
            Key::Enter,
            Key::Down,
            Key::Up,
            Key::PageDown,
            Key::Backspace,
        ] {
            assert_eq!(popup.on(&press(code)), None, "{code:?}");
        }
        // Nothing but keys reach the box.
        assert_eq!(popup.on(&Event::Tick), None);
        assert_eq!(popup.on(&Event::WindowResize(80, 24)), None);
        assert_eq!(popup.on(&Event::None), None);
        assert_eq!(popup.state(), State::None);
    }

    #[test]
    fn ctrl_c_and_ctrl_d_quit_at_once() {
        let mut popup = shown(&Pending::Delete(3, "  ^^^ second".to_string()));
        for code in [Key::Char('c'), Key::Char('d')] {
            assert_eq!(
                popup.on(&key(code, KeyModifiers::CONTROL)),
                Some(Msg::QuitNow)
            );
            // Without Ctrl they are letters the box ignores.
            assert_eq!(popup.on(&press(code)), None);
        }
    }

    #[test]
    fn the_quit_box_is_centered_with_colored_keys() {
        let mut popup = shown(&Pending::Quit);
        let (buffer, rows) = drawn(&mut popup, 70, 20);
        let all = rows.join("\n");
        assert!(all.contains(" quit "), "title missing: {all}");
        assert!(all.contains("Quit specdev tui?"), "question missing: {all}");
        assert!(
            all.contains("y yes   n no   esc cancel"),
            "key line missing: {all}"
        );
        // Rounded border, 40 columns wide, in the middle of the screen.
        let top = rows.iter().find(|r| r.contains(" quit ")).expect("a box");
        let cells: Vec<char> = top.chars().collect();
        let left = cells.iter().position(|&c| c == '╭').unwrap();
        let right = cells.iter().position(|&c| c == '╮').unwrap();
        assert_eq!(right - left + 1, 40);
        assert_eq!(left, (70 - 40) / 2);
        // The question and the key line are centered in the box.
        let gaps = |row: &str, text: &str| -> (usize, usize) {
            let start = row[..row.find(text).unwrap()].chars().count();
            let end = start + text.chars().count();
            (start - (left + 2), (right - 1) - end)
        };
        let question = rows
            .iter()
            .find(|r| r.contains("Quit specdev tui?"))
            .unwrap();
        let keys = rows.iter().find(|r| r.contains("esc cancel")).unwrap();
        let (qs, qe) = gaps(question, "Quit specdev tui?");
        assert!(qs.abs_diff(qe) <= 1, "question not centered: {question:?}");
        let (ks, ke) = gaps(keys, "y yes   n no   esc cancel");
        assert!(ks.abs_diff(ke) <= 1, "keys not centered: {keys:?}");
        // `y` and `n` carry their answer colors, `esc cancel` stays muted.
        let y = cell_of(&buffer, &rows, "y yes");
        assert!(y.modifier.contains(Modifier::BOLD));
        assert_eq!(y.fg, popup.theme.checkbox_done.fg.unwrap());
        let n = cell_of(&buffer, &rows, "n no");
        assert!(n.modifier.contains(Modifier::BOLD));
        assert_eq!(n.fg, popup.theme.remark.fg.unwrap());
        assert_eq!(
            cell_of(&buffer, &rows, "esc cancel").fg,
            popup.theme.muted.fg.unwrap()
        );
        // The frame and its title are the dialog color.
        let corner = cell_of(&buffer, &rows, "╭");
        assert_eq!(corner.fg, popup.theme.dialog.fg.unwrap());
        let title = cell_of(&buffer, &rows, " quit ");
        assert!(title.modifier.contains(Modifier::BOLD));
        assert_eq!(title.fg, popup.theme.dialog.fg.unwrap());
    }

    #[test]
    fn the_delete_box_names_the_remark() {
        let mut popup = shown(&Pending::Delete(3, "  ^^^ second".to_string()));
        let (_, rows) = drawn(&mut popup, 70, 20);
        let all = rows.join("\n");
        assert!(all.contains(" delete remark "), "title missing: {all}");
        assert!(
            all.contains("Delete \"^^^ second\"?"),
            "question missing: {all}"
        );
        assert!(
            all.contains("y yes   n no   esc cancel"),
            "key line missing: {all}"
        );
        assert!(rows.iter().any(|r| r.contains('╭')), "a box");
    }

    #[test]
    fn the_delete_task_box_shows_the_warning_and_colors_yes_as_blocked() {
        let mut popup = shown(&delete_task());
        let (buffer, rows) = drawn(&mut popup, 70, 20);
        let top = rows
            .iter()
            .position(|row| row.contains("╭ delete task "))
            .unwrap();
        let title = format!("Finished work {}…", "x".repeat(26));
        for (row, question) in rows[top + 1..top + 4].iter().zip([
            "Delete task k7f3 finished-work?",
            title.as_str(),
            "Its timeline and links go too; this can't be undone.",
        ]) {
            assert!(row.contains(question), "{row}");
            assert_eq!(
                cell_of(&buffer, &rows, question).fg,
                popup.theme.heading.fg.unwrap()
            );
        }
        assert!(rows[top + 4].trim().trim_matches('│').trim().is_empty());
        assert!(rows[top + 5].contains("y yes   n no   esc cancel"));
        let yes = cell_of(&buffer, &rows, "y yes");
        assert!(yes.modifier.contains(Modifier::BOLD));
        assert_eq!(yes.fg, popup.theme.task_blocked.fg.unwrap());
    }

    #[test]
    fn the_approve_box_says_what_approving_does() {
        let mut popup = shown(&approve());
        assert_eq!(popup.title, " approve draft ");
        // Wide enough for the longest line: every sentence on one row.
        let (buffer, rows) = drawn(&mut popup, 100, 20);
        let top = rows
            .iter()
            .position(|row| row.contains("╭ approve draft "))
            .unwrap();
        for question in [
            "Approve k7f3?",
            "Show stored tasks",
            EXPLANATION,
            "Open ^^^ remarks still block that move.",
        ] {
            assert!(
                rows[top + 1..top + 5]
                    .iter()
                    .any(|row| row.contains(question)),
                "`{question}` missing: {rows:#?}"
            );
            assert_eq!(
                cell_of(&buffer, &rows, question).fg,
                popup.theme.heading.fg.unwrap()
            );
        }
        assert!(rows[top + 5].trim().trim_matches('│').trim().is_empty());
        assert!(rows[top + 6].contains("y yes   n no   esc cancel"));
        let cells: Vec<char> = rows[top].chars().collect();
        let left = cells.iter().position(|&c| c == '╭').unwrap();
        let right = cells.iter().position(|&c| c == '╮').unwrap();
        assert_eq!(
            (left, right - left + 1),
            ((100 - 87) / 2, 87),
            "as wide as its longest line, in the middle: {rows:#?}"
        );
        // Approving is a go, not a destruction: `y` keeps the done color.
        let yes = cell_of(&buffer, &rows, "y yes");
        assert!(yes.modifier.contains(Modifier::BOLD));
        assert_eq!(yes.fg, popup.theme.checkbox_done.fg.unwrap());
    }

    #[test]
    fn a_narrow_screen_wraps_the_explanation_at_its_words() {
        let mut popup = shown(&approve());
        // An 80-column screen: the box fills it and the long sentence takes
        // two rows, complete, rather than being cut at the edge.
        let (_, rows) = drawn(&mut popup, 80, 20);
        let top = rows
            .iter()
            .position(|row| row.contains("╭ approve draft "))
            .unwrap();
        assert!(rows[top].starts_with("╭ approve draft "), "{rows:#?}");
        assert!(rows[top].ends_with('╮'), "{rows:#?}");
        let inside = |row: &str| row.trim().trim_matches('│').trim().to_string();
        assert_eq!(inside(&rows[top + 1]), "Approve k7f3?");
        assert_eq!(inside(&rows[top + 2]), "Show stored tasks");
        assert_eq!(
            inside(&rows[top + 3]),
            "Records your approval. The agent may then move it draft → ready and start"
        );
        assert_eq!(inside(&rows[top + 4]), "the work.");
        assert_eq!(
            inside(&rows[top + 5]),
            "Open ^^^ remarks still block that move."
        );
        assert!(rows[top + 7].contains("y yes   n no   esc cancel"));
    }

    #[test]
    fn lines_wrap_at_words_and_a_long_word_gets_its_own_row() {
        assert_eq!(wrap_words("", 10), vec![""]);
        assert_eq!(wrap_words("fits here", 20), vec!["fits here"]);
        assert_eq!(wrap_words("fits here", 9), vec!["fits here"]);
        assert_eq!(wrap_words("fits here", 8), vec!["fits", "here"]);
        assert_eq!(wrap_words("a bbb ccc", 7), vec!["a bbb", "ccc"]);
        assert_eq!(wrap_words("oneword", 3), vec!["oneword"]);
        assert_eq!(wrap_words("oneword next", 0), vec!["oneword", "next"]);
        assert_eq!(longest_line("short\nmuch longer line\n"), 16);
        assert_eq!(longest_line(""), 0);
    }

    #[test]
    fn a_box_never_draws_a_cursor() {
        // Unlike the composer, the popup leaves the terminal cursor where it was.
        let mut popup = shown(&Pending::Quit);
        let mut term = Terminal::new(TestBackend::new(70, 20)).unwrap();
        term.draw(|f| popup.view(f, f.area())).unwrap();
        assert_eq!(term.backend().cursor_position().x, 0);
    }

    #[test]
    fn a_tiny_screen_clips_the_box() {
        let mut popup = shown(&Pending::Delete(3, "  ^^^ second".to_string()));
        // Narrower than the box and flatter: what fits is drawn, nothing panics.
        let (_, rows) = drawn(&mut popup, 20, 3);
        assert!(rows[0].contains("╭ delete remark "), "{rows:#?}");
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn a_box_is_centered_and_clipped_to_its_area() {
        let area = centered(Rect::new(2, 3, 70, 20), 40, 5);
        assert_eq!(area, Rect::new(2 + 15, 3 + 7, 40, 5));
        // Wider or taller than the area: it fills that side from the area's edge.
        assert_eq!(
            centered(Rect::new(0, 0, 30, 3), 40, 5),
            Rect::new(0, 0, 30, 3)
        );
    }
}

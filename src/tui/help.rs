//! The help popup (port of render::draw_help and the help key of the old `App`). Owner: tester (task 0048).
//!
//! The model mounts it over the panes and umounts it when it closes; it
//! shows nothing of the model's. Any key closes it, and only closes it: the
//! panes under it stay put.

use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::layout::Rect;
use tuirealm::ratatui::style::Style;
use tuirealm::ratatui::text::Line;
use tuirealm::ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use tuirealm::state::State;

use super::app::Msg;
use super::confirm::centered;

#[derive(Default)]
pub struct HelpPopup {
    props: Props,
}

impl HelpPopup {
    /// The help text: the keys, then two notes, then how to leave.
    fn lines() -> Vec<Line<'static>> {
        vec![
            Line::raw(""),
            Line::styled("specdev tui", Style::new().bold()),
            Line::raw(""),
            Line::raw("  Tab        switch files / view pane"),
            Line::raw("  ↑↓ or j/k  move (files: entry, view: block or item)"),
            Line::raw("  PgUp/PgDn  page the files or the view"),
            Line::raw("  → or l     files → view → list items (> also steps in)"),
            Line::raw("  ← or h     list items → view → files (< also steps out)"),
            Line::raw(
                "  Enter/→    folder or done row: open or close it (space too)",
            ),
            Line::raw(
                "  ← or h     closes an open fold row · a file goes up to its folder",
            ),
            Line::raw(
                "  [ / ]      previous / next group (tracks / tasks / specs)",
            ),
            Line::raw(
                "  Enter/g    focus view (files) · Enter acts on the view thread",
            ),
            Line::raw(
                "  Enter/e    reword an open ^^^ · follow up after &&& · add if none",
            ),
            Line::raw("  c          add a new ^^^ to the block or item"),
            Line::raw("  d          delete the newest unanswered ^^^ (confirms)"),
            Line::raw(
                "  d          files: delete a done or dropped task (confirms)",
            ),
            Line::raw("  space      stored task: tick / untick a checkbox"),
            Line::raw("  a          stored task: add a timeline comment"),
            Line::raw("  A          stored draft: approve it (confirms)"),
            Line::raw("  r / s      jump to tracks / specs · t tasks"),
            Line::raw("  Ctrl+P     command palette"),
            Line::raw(
                "  Esc        keep draft · leave list · back to files · quit",
            ),
            Line::raw("  q          quit: asks y / n (Ctrl-C quits at once)"),
            Line::raw("  moving the files cursor previews the file at once;"),
            Line::raw(
                "  comment drafts survive Esc and reopen on the same target.",
            ),
            Line::raw(""),
            Line::styled("any key closes this help", Style::new().dim()),
        ]
    }
}

impl Component for HelpPopup {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let popup = centered(area, area.width * 60 / 100, 29);
        let block = Block::bordered()
            .border_type(BorderType::Thick)
            .title(" help ");
        f.render_widget(Clear, popup);
        f.render_widget(Paragraph::new(Self::lines()).block(block), popup);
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

impl AppComponent<Msg, NoUserEvent> for HelpPopup {
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        // Any key closes the help, and does only that.
        matches!(ev, Event::Keyboard(_)).then_some(Msg::CloseHelp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tuirealm::event::{Key, KeyEvent};
    use tuirealm::ratatui::Terminal;
    use tuirealm::ratatui::backend::TestBackend;
    use tuirealm::ratatui::buffer::Cell;
    use tuirealm::ratatui::style::Modifier;

    fn press(code: Key) -> Event<NoUserEvent> {
        Event::Keyboard(KeyEvent::from(code))
    }

    /// Draw `popup` on a `width` × `height` screen: the cells and the text by row.
    fn drawn(
        popup: &mut HelpPopup,
        width: u16,
        height: u16,
    ) -> (Vec<Cell>, Vec<String>) {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| popup.view(f, f.area())).unwrap();
        let buffer = term.backend().buffer().clone();
        let rows = (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
            .collect();
        (buffer.content().to_vec(), rows)
    }

    /// The cell where `needle` starts on the first row that holds it.
    fn cell_of(
        cells: &[Cell],
        width: usize,
        rows: &[String],
        needle: &str,
    ) -> Cell {
        let y = rows.iter().position(|r| r.contains(needle)).unwrap();
        let x = rows[y][..rows[y].find(needle).unwrap()].chars().count();
        cells[y * width + x].clone()
    }

    #[test]
    fn any_key_closes_it() {
        let mut popup = HelpPopup::default();
        for code in [
            Key::Char('j'),
            Key::Char('q'),
            Key::Char('?'),
            Key::Char('d'),
            Key::Esc,
            Key::Tab,
            Key::Enter,
            Key::Up,
            Key::PageDown,
            Key::Backspace,
            Key::Function(1),
        ] {
            assert_eq!(popup.on(&press(code)), Some(Msg::CloseHelp), "{code:?}");
        }
    }

    #[test]
    fn only_keys_close_it() {
        let mut popup = HelpPopup::default();
        assert_eq!(popup.on(&Event::Tick), None);
        assert_eq!(popup.on(&Event::WindowResize(80, 24)), None);
        assert_eq!(popup.on(&Event::None), None);
        assert_eq!(popup.state(), State::None);
    }

    #[test]
    fn renders_the_keys_in_a_centered_box() {
        // The box takes sixty percent of the screen; at 120 that fits the longest line.
        let mut popup = HelpPopup::default();
        let (cells, rows) = drawn(&mut popup, 120, 30);
        let all = rows.join("\n");
        assert!(all.contains(" help "), "title missing: {all}");
        for line in [
            "specdev tui",
            "Tab        switch files / view pane",
            "↑↓ or j/k  move (files: entry, view: block or item)",
            "PgUp/PgDn  page the files or the view",
            "→ or l     files → view → list items (> also steps in)",
            "← or h     list items → view → files (< also steps out)",
            "Enter/→    folder or done row: open or close it (space too)",
            "← or h     closes an open fold row · a file goes up to its folder",
            "[ / ]      previous / next group (tracks / tasks / specs)",
            "Enter/g    focus view (files) · Enter acts on the view thread",
            "Enter/e    reword an open ^^^ · follow up after &&& · add if none",
            "c          add a new ^^^ to the block or item",
            "d          delete the newest unanswered ^^^ (confirms)",
            "d          files: delete a done or dropped task (confirms)",
            "space      stored task: tick / untick a checkbox",
            "a          stored task: add a timeline comment",
            "A          stored draft: approve it (confirms)",
            "r / s      jump to tracks / specs · t tasks",
            "Ctrl+P     command palette",
            "Esc        keep draft · leave list · back to files · quit",
            "q          quit: asks y / n (Ctrl-C quits at once)",
            "moving the files cursor previews the file at once;",
            "comment drafts survive Esc and reopen on the same target.",
            "any key closes this help",
        ] {
            assert!(all.contains(line), "`{line}` missing: {all}");
        }
        assert!(!all.contains("m          stored task"), "{all}");
        // Sixty percent of the screen wide, in the middle, with one thick frame.
        let top = rows.iter().find(|r| r.contains(" help ")).expect("a box");
        let frame: Vec<char> = top.chars().collect();
        let left = frame.iter().position(|&c| c == '┏').unwrap();
        let right = frame.iter().position(|&c| c == '┓').unwrap();
        assert_eq!((left, right), (24, 95), "{top:?}");
        assert_eq!(
            rows.iter().filter(|r| r.contains('┏')).count(),
            1,
            "one frame"
        );
        assert!(top.contains("┏ help "), "the title on the frame: {top:?}");
        // The heading is bold, the last line dim.
        let heading = cell_of(&cells, 120, &rows, "specdev tui");
        assert!(heading.modifier.contains(Modifier::BOLD));
        assert!(
            cell_of(&cells, 120, &rows, "any key closes")
                .modifier
                .contains(Modifier::DIM)
        );
    }

    #[test]
    fn a_tiny_screen_clips_the_help() {
        let mut popup = HelpPopup::default();
        // Narrower than the longest line and flatter than the text: lines
        // are cut at the box's edge, nothing panics. The box opens with a
        // blank line, so the heading is on the third row.
        let (_, rows) = drawn(&mut popup, 30, 6);
        assert!(rows[0].contains("┏ help "), "{rows:#?}");
        assert!(rows[2].contains("specdev tui"), "{rows:#?}");
        assert_eq!(rows.len(), 6);
    }
}

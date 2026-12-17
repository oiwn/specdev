//! The help popup and the legend of task icons (port of render::draw_help
//! and the help key of the old `App`). Owner: tester (task 0048).
//!
//! The model mounts either over the panes and unmounts it when it closes;
//! it shows nothing of the model's. Any key closes it, and only closes it:
//! the panes under it stay put.

use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::layout::Rect;
use tuirealm::ratatui::style::Style;
use tuirealm::ratatui::text::{Line, Span};
use tuirealm::ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use tuirealm::state::State;

use super::app::Msg;
use super::confirm::centered;
use super::theme::{ICONS, Theme};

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
            Line::raw("  Tab        switch work / mail screen (Shift-Tab too)"),
            Line::raw(
                "  b          hide / show the files pane (view gets the width)",
            ),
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
            Line::raw("  a          stored draft: approve it (confirms)"),
            Line::raw("  L          legend: what each task icon means"),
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
            Line::styled("any key closes this help", Style::new().dim()),
        ]
    }
}

impl Component for HelpPopup {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        // Room for the 27 lines and their frame.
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

/// The legend of the task icons (`L`): one line per state, the icon in the
/// color the list gives it, then what the state means. It works like the
/// help: any key closes it, and only closes it.
pub struct LegendPopup {
    props: Props,
    theme: Theme,
}

impl LegendPopup {
    pub fn new(theme: Theme) -> Self {
        Self {
            props: Props::default(),
            theme,
        }
    }

    /// The lines of the box: a heading, each icon with its legend, and how
    /// to leave.
    fn lines(&self) -> Vec<Line<'static>> {
        let mut lines = vec![
            Line::raw(""),
            Line::styled("  task icons", Style::new().bold()),
            Line::raw(""),
        ];
        for icon in &ICONS {
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(icon.glyph, self.theme.task_style(icon.state)),
                Span::raw("  "),
                Span::raw(icon.legend),
            ]));
        }
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            "  any key closes this legend",
            Style::new().dim(),
        ));
        lines
    }
}

impl Component for LegendPopup {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let lines = self.lines();
        // As wide as the longest line, with a column of air on each side
        // (the lines carry the left one), and as tall as the text.
        let longest = lines.iter().map(Line::width).max().unwrap_or(0);
        let width = u16::try_from(longest + 4).unwrap_or(u16::MAX);
        let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
        let popup = centered(area, width, height);
        let block = Block::bordered()
            .border_type(BorderType::Thick)
            .title(" legend ");
        f.render_widget(Clear, popup);
        f.render_widget(Paragraph::new(lines).block(block), popup);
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

impl AppComponent<Msg, NoUserEvent> for LegendPopup {
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        // Any key closes the legend, and does only that.
        matches!(ev, Event::Keyboard(_)).then_some(Msg::CloseLegend)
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
    fn drawn<C: Component>(
        popup: &mut C,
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

    /// The theme the popups are tested with.
    fn theme() -> Theme {
        Theme::resolve(&crate::config::Palette::default()).unwrap()
    }

    /// What a style paints on a cell: its foreground and its modifiers.
    fn painted(style: Style) -> (tuirealm::ratatui::style::Color, Modifier) {
        let mut cell = Cell::default();
        cell.set_style(style);
        (cell.fg, cell.modifier)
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
            "Tab        switch work / mail screen (Shift-Tab too)",
            "b          hide / show the files pane (view gets the width)",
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
            "a          stored draft: approve it (confirms)",
            "L          legend: what each task icon means",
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

    #[test]
    fn any_key_closes_the_legend() {
        let mut popup = LegendPopup::new(theme());
        for code in [
            Key::Char('j'),
            Key::Char('q'),
            Key::Char('?'),
            Key::Char('L'),
            Key::Char('l'),
            Key::Esc,
            Key::Tab,
            Key::Enter,
            Key::Up,
            Key::Backspace,
        ] {
            assert_eq!(popup.on(&press(code)), Some(Msg::CloseLegend), "{code:?}");
        }
        // Nothing but a key reaches it, and it holds no state.
        assert_eq!(popup.on(&Event::Tick), None);
        assert_eq!(popup.on(&Event::WindowResize(80, 24)), None);
        assert_eq!(popup.on(&Event::None), None);
        assert_eq!(popup.state(), State::None);
    }

    #[test]
    fn the_legend_shows_each_icon_in_its_color() {
        let mut popup = LegendPopup::new(theme());
        let (cells, rows) = drawn(&mut popup, 80, 24);
        let all = rows.join("\n");
        assert!(all.contains("┏ legend "), "{all}");
        assert!(all.contains("task icons"), "{all}");
        assert!(all.contains("any key closes this legend"), "{all}");
        // One line per icon, in the table's order: the glyph, then the words.
        let first = rows
            .iter()
            .position(|row| row.contains("?  draft"))
            .unwrap();
        for (at, icon) in ICONS.iter().enumerate() {
            // The frame is thick, so the side border is `┃`.
            let row = &rows[first + at];
            assert!(
                row.contains(&format!("┃  {}  {}", icon.glyph, icon.legend)),
                "{}: {all}",
                icon.legend
            );
            let glyph = cell_of(&cells, 80, &rows, &format!("{}  ", icon.glyph));
            assert_eq!(
                (glyph.fg, glyph.modifier),
                painted(popup.theme.task_style(icon.state)),
                "{}",
                icon.legend
            );
        }
        // The heading is bold, the last line dim.
        assert!(
            cell_of(&cells, 80, &rows, "task icons")
                .modifier
                .contains(Modifier::BOLD)
        );
        assert!(
            cell_of(&cells, 80, &rows, "any key closes this legend")
                .modifier
                .contains(Modifier::DIM)
        );
    }

    #[test]
    fn a_tiny_screen_clips_the_legend() {
        let mut popup = LegendPopup::new(theme());
        // Narrower than a line and flatter than the text: the box is cut at
        // the screen's edge, the first rows still show, nothing panics.
        let (_, rows) = drawn(&mut popup, 20, 6);
        assert!(rows[0].contains("┏ legend "), "{rows:#?}");
        assert!(rows[2].contains("task icons"), "{rows:#?}");
        assert_eq!(rows.len(), 6);
    }
}

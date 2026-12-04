//! The Statistics popup: the project snapshot `stats::ProjectStats` collected,
//! in a scrollable box. The model collects the numbers before mounting it;
//! the box only scrolls and reports `CloseStats`.

use tuirealm::command::{Cmd, CmdResult};
use tuirealm::component::{AppComponent, Component};
use tuirealm::event::{Event, Key, NoUserEvent};
use tuirealm::props::{AttrValue, Attribute, Props, QueryResult};
use tuirealm::ratatui::Frame;
use tuirealm::ratatui::layout::Rect;
use tuirealm::ratatui::text::Line;
use tuirealm::ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use tuirealm::state::State;

use super::app::Msg;
use super::confirm::centered;
use super::stats::ProjectStats;
use super::theme::Theme;

/// Rows moved by PgUp/PgDn.
const PAGE: usize = 10;

pub(crate) struct StatsPopup {
    props: Props,
    theme: Theme,
    stats: ProjectStats,
    /// The first text row shown.
    offset: usize,
    /// How many text rows the last draw had; scrolling clamps to it.
    visible: usize,
}

impl StatsPopup {
    pub(crate) fn new(stats: ProjectStats, theme: Theme) -> Self {
        Self {
            props: Props::default(),
            theme,
            stats,
            offset: 0,
            visible: PAGE,
        }
    }

    /// The box's rows: the snapshot, then one muted line of keys.
    fn lines(&self) -> Vec<Line<'static>> {
        let mut lines = self.stats.lines(&self.theme);
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            "↑↓/j/k scroll · PgUp/PgDn page · Esc/q close",
            self.theme.muted.dim(),
        ));
        lines
    }

    /// Move the view by `delta` rows, staying within the text.
    fn scroll(&mut self, delta: isize) {
        let len = self.stats.lines(&self.theme).len() + 2;
        let max = len.saturating_sub(self.visible) as isize;
        self.offset = (self.offset as isize + delta).clamp(0, max) as usize;
    }
}

impl Component for StatsPopup {
    fn view(&mut self, f: &mut Frame, area: Rect) {
        let lines = self.lines();
        let height =
            (lines.len() as u16 + 2).min(area.height.saturating_sub(2).max(4));
        let popup = centered(area, area.width * 60 / 100, height);
        let block = Block::bordered()
            .border_type(BorderType::Thick)
            .border_style(self.theme.dialog)
            .title(" Statistics ")
            .title_style(self.theme.heading);
        self.visible = block.inner(popup).height as usize;
        self.offset = self.offset.min(lines.len().saturating_sub(self.visible));
        f.render_widget(Clear, popup);
        f.render_widget(
            Paragraph::new(lines)
                .block(block)
                .scroll((self.offset as u16, 0)),
            popup,
        );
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

impl AppComponent<Msg, NoUserEvent> for StatsPopup {
    fn on(&mut self, ev: &Event<NoUserEvent>) -> Option<Msg> {
        let Event::Keyboard(key) = ev else {
            return None;
        };
        match key.code {
            Key::Esc | Key::Char('q') => Some(Msg::CloseStats),
            Key::Up | Key::Char('k') => {
                self.scroll(-1);
                None
            }
            Key::Down | Key::Char('j') => {
                self.scroll(1);
                None
            }
            Key::PageUp => {
                self.scroll(-(PAGE as isize));
                None
            }
            Key::PageDown => {
                self.scroll(PAGE as isize);
                None
            }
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

    /// Draw the box and return the screen's text by row.
    fn drawn(popup: &mut StatsPopup, width: u16, height: u16) -> Vec<String> {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| popup.view(f, f.area())).unwrap();
        let buffer = term.backend().buffer();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn esc_and_q_close_it_and_other_keys_do_not() {
        let mut popup = StatsPopup::new(ProjectStats::default(), theme());
        assert_eq!(popup.on(&press(Key::Esc)), Some(Msg::CloseStats));
        assert_eq!(popup.on(&press(Key::Char('q'))), Some(Msg::CloseStats));
        for code in [Key::Char('x'), Key::Enter, Key::Tab, Key::Left] {
            assert_eq!(popup.on(&press(code)), None, "{code:?}");
        }
        assert_eq!(popup.on(&Event::Tick), None);
        assert_eq!(popup.state(), State::None);
    }

    #[test]
    fn arrows_jk_page_without_leaving_the_text() {
        let mut popup = StatsPopup::new(ProjectStats::default(), theme());
        drawn(&mut popup, 80, 14);
        // Four rows sit below the first screenful.
        assert_eq!(popup.offset, 0);
        assert_eq!(popup.on(&press(Key::Up)), None);
        assert_eq!(popup.offset, 0, "up at the top stays put");
        popup.on(&press(Key::Down));
        popup.on(&press(Key::Char('j')));
        assert_eq!(popup.offset, 2);
        popup.on(&press(Key::Up));
        assert_eq!(popup.offset, 1);
        popup.on(&press(Key::Char('k')));
        assert_eq!(popup.offset, 0);

        popup.on(&press(Key::PageDown));
        assert_eq!(popup.offset, 4, "page down stops at the last row");
        popup.on(&press(Key::PageDown));
        assert_eq!(popup.offset, 4);
        popup.on(&press(Key::PageUp));
        assert_eq!(popup.offset, 0);
    }

    #[test]
    fn renders_the_snapshot_in_a_dialog_box() {
        let mut popup = StatsPopup::new(ProjectStats::default(), theme());
        let rows = drawn(&mut popup, 100, 30);
        let all = rows.join("\n");
        assert!(all.contains("┏ Statistics "), "{all}");
        for needle in ["Specs", "Tracks", "Tasks", "Activity", "store offline"] {
            assert!(all.contains(needle), "`{needle}` missing: {all}");
        }
        assert!(all.contains("Esc/q close"), "{all}");
    }

    #[test]
    fn scrolling_moves_the_visible_rows() {
        let mut popup = StatsPopup::new(ProjectStats::default(), theme());
        let before = drawn(&mut popup, 80, 14);
        popup.on(&press(Key::PageDown));
        let after = drawn(&mut popup, 80, 14);
        assert_ne!(before, after);
        assert!(!before.iter().any(|row| row.contains("Esc/q close")));
        assert!(after.iter().any(|row| row.contains("Esc/q close")));
    }
}

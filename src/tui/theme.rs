//! The effective palette (a built-in theme layered under `specdev.toml`'s
//! `[tui.palette]`) resolved into ratatui styles, and the task icons: one
//! glyph per task state, with the color it wears. Color strings are
//! validated here, not in `config`, so a typo fails at `specdev tui`
//! startup with the offending key named.

use ratatui::style::{Color, Style};
use specdev_api::routes::MessageKind;
use specdev_api::task::{Stage, Status};

use crate::Error;
use crate::config::Palette;

/// Styles for every element the viewer draws.
#[derive(Debug, Clone)]
pub struct Theme {
    pub heading: Style,
    pub muted: Style,
    pub frontmatter: Style,
    pub code: Style,
    pub checkbox_done: Style,
    pub checkbox_open: Style,
    pub remark: Style,
    pub answer: Style,
    /// Selection accent as a foreground (borders, unfocused cursor).
    pub selection: Style,
    /// Solid cursor bar: dark text on the selection color.
    pub selection_bar: Style,
    pub dialog: Style,
    pub border: Style,
    pub task_draft: Style,
    pub task_ready: Style,
    pub task_in_progress: Style,
    pub task_approval: Style,
    pub task_blocked: Style,
    pub task_done: Style,
    pub task_dropped: Style,
}

impl Theme {
    pub fn resolve(palette: &Palette) -> Result<Self, Error> {
        let color = |key: &'static str, value: &str| -> Result<Color, Error> {
            parse_color(value).ok_or_else(|| {
                Error::Config(format!(
                    "tui.palette.{key}: unknown color `{value}` (named color or #rrggbb)"
                ))
            })
        };
        let selection = color("selection", &palette.selection)?;
        Ok(Self {
            heading: Style::new().fg(color("heading", &palette.heading)?).bold(),
            muted: Style::new().fg(color("muted", &palette.muted)?),
            frontmatter: Style::new()
                .fg(color("frontmatter", &palette.frontmatter)?),
            code: Style::new().fg(color("code", &palette.code)?),
            checkbox_done: Style::new()
                .fg(color("checkbox_done", &palette.checkbox_done)?),
            checkbox_open: Style::new()
                .fg(color("checkbox_open", &palette.checkbox_open)?),
            remark: Style::new().fg(color("remark", &palette.remark)?),
            answer: Style::new().fg(color("answer", &palette.answer)?),
            selection: Style::new().fg(selection).bold(),
            // Truecolor black: terminal themes can remap ANSI black to gray.
            selection_bar: Style::new()
                .bg(selection)
                .fg(Color::Rgb(0, 0, 0))
                .bold(),
            dialog: Style::new().fg(color("dialog", &palette.dialog)?),
            border: Style::new().fg(color("border", &palette.border)?),
            task_draft: Style::new().fg(color("task_draft", &palette.task_draft)?),
            task_ready: Style::new().fg(color("task_ready", &palette.task_ready)?),
            task_in_progress: Style::new()
                .fg(color("task_in_progress", &palette.task_in_progress)?),
            task_approval: Style::new()
                .fg(color("task_approval", &palette.task_approval)?),
            task_blocked: Style::new()
                .fg(color("task_blocked", &palette.task_blocked)?),
            task_done: Style::new().fg(color("task_done", &palette.task_done)?),
            task_dropped: Style::new()
                .fg(color("task_dropped", &palette.task_dropped)?),
        })
    }

    /// A mail message kind's color on the mail screen: reports and questions
    /// stand out, answers take the answer color, prompts and notes are muted.
    pub fn message_kind_style(&self, kind: MessageKind) -> Style {
        match kind {
            MessageKind::Report => self.checkbox_done.bold(),
            MessageKind::Question => self.task_approval.bold(),
            MessageKind::Answer => self.answer,
            MessageKind::Prompt | MessageKind::Note => self.muted,
        }
    }

    /// The color of a task state's icon: the status color. An approved
    /// draft wears the color of the `approved` word its icon replaces, and
    /// the closed tasks are dim, as their dots were.
    pub fn task_style(&self, state: TaskState) -> Style {
        match state {
            TaskState::ApprovedDraft => self.checkbox_done,
            _ => match state.status() {
                Status::Draft => self.task_draft,
                Status::Ready => self.task_ready,
                Status::InProgress => self.task_in_progress,
                Status::Approval => self.task_approval,
                Status::Blocked => self.task_blocked,
                Status::Done => self.task_done.dim(),
                Status::Dropped => self.task_dropped.dim(),
            },
        }
    }
}

/// A task state that has an icon: a status, the stage of an in-progress
/// task, or a draft the operator approved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Draft,
    /// A draft the operator approved: still `draft`, but the agent's move.
    ApprovedDraft,
    Ready,
    /// An in-progress task, at its stage.
    Stage(Stage),
    Approval,
    Blocked,
    Done,
    Dropped,
}

impl TaskState {
    /// The state of a task: its status, its stage while in progress, and
    /// the approval that only a draft wears (every task past draft was
    /// approved to get there).
    pub fn of(status: Status, stage: Option<Stage>, approved: bool) -> Self {
        match status {
            Status::Draft if approved => Self::ApprovedDraft,
            Status::Draft => Self::Draft,
            // A stage this build doesn't know reads as the first one.
            Status::InProgress => Self::Stage(stage.unwrap_or(Stage::Implement)),
            Status::Ready => Self::Ready,
            Status::Approval => Self::Approval,
            Status::Blocked => Self::Blocked,
            Status::Done => Self::Done,
            Status::Dropped => Self::Dropped,
        }
    }

    /// The state a list row names, as `ready` or `in-progress/verify`;
    /// `None` for a status this build doesn't know.
    pub fn parse(status: &str, approved: bool) -> Option<Self> {
        let (name, stage) = status
            .split_once('/')
            .map_or((status, None), |(name, stage)| (name, Some(stage)));
        let status = name.parse().ok()?;
        let stage = stage.and_then(|stage| stage.parse().ok());
        Some(Self::of(status, stage, approved))
    }

    /// The row of the icon table: the glyph and the legend's line.
    pub fn icon(self) -> &'static Icon {
        ICONS
            .iter()
            .find(|icon| icon.state == self)
            .expect("every task state has an icon")
    }

    /// The status whose color the state wears.
    pub fn status(self) -> Status {
        match self {
            Self::Draft | Self::ApprovedDraft => Status::Draft,
            Self::Ready => Status::Ready,
            Self::Stage(_) => Status::InProgress,
            Self::Approval => Status::Approval,
            Self::Blocked => Status::Blocked,
            Self::Done => Status::Done,
            Self::Dropped => Status::Dropped,
        }
    }
}

/// One task state, the glyph that stands for it, and what the legend says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Icon {
    pub state: TaskState,
    /// One character, one cell wide in a monospace font: no emoji, and
    /// nothing East Asian wide or ambiguous. `icons_are_one_cell_wide`
    /// keeps it so.
    pub glyph: &'static str,
    /// The legend's line: the status, then what it means for the operator.
    pub legend: &'static str,
}

/// Icons in the table: draft, approved draft and ready; the four stages of
/// an in-progress task; approval, blocked, done and dropped.
pub const ICONS_LEN: usize = 3 + 4 + 4;

/// Every task state and its icon, in pipeline order. This is the one place
/// the glyphs are written; the list rows, the task header, and the legend
/// all read it.
pub const ICONS: [Icon; ICONS_LEN] = [
    Icon {
        state: TaskState::Draft,
        glyph: "?",
        legend: "draft · waits for your approval",
    },
    Icon {
        state: TaskState::ApprovedDraft,
        glyph: "◉",
        legend: "approved draft · waits for the agent",
    },
    Icon {
        state: TaskState::Ready,
        glyph: "▪",
        legend: "ready · waits to start",
    },
    Icon {
        state: TaskState::Stage(Stage::Implement),
        glyph: "∆",
        legend: "in progress · implement: the agent builds it",
    },
    Icon {
        state: TaskState::Stage(Stage::Verify),
        glyph: "⊤",
        legend: "in progress · verify: the agent runs the checks",
    },
    Icon {
        state: TaskState::Stage(Stage::Review),
        glyph: "◊",
        legend: "in progress · review: findings are checked",
    },
    Icon {
        state: TaskState::Stage(Stage::Fix),
        glyph: "↩",
        legend: "in progress · fix: the agent reworks it",
    },
    Icon {
        state: TaskState::Approval,
        glyph: "!",
        legend: "approval · waits for your acceptance",
    },
    Icon {
        state: TaskState::Blocked,
        glyph: "⊘",
        legend: "blocked · stuck until the blocker is gone",
    },
    Icon {
        state: TaskState::Done,
        glyph: "✓",
        legend: "done · closed, its summary in the changelog",
    },
    Icon {
        state: TaskState::Dropped,
        glyph: "⊗",
        legend: "dropped · not wanted",
    },
];

/// A named ratatui color (lowercase, spaces or underscores) or `#rrggbb`.
pub fn parse_color(value: &str) -> Option<Color> {
    let named = value.trim().to_lowercase().replace(' ', "_");
    let color = match named.as_str() {
        "reset" => Color::Reset,
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "gray" | "grey" => Color::Gray,
        "dark_gray" | "dark_grey" => Color::DarkGray,
        "light_red" => Color::LightRed,
        "light_green" => Color::LightGreen,
        "light_yellow" => Color::LightYellow,
        "light_blue" => Color::LightBlue,
        "light_magenta" => Color::LightMagenta,
        "light_cyan" => Color::LightCyan,
        "white" => Color::White,
        _ => return hex_color(value.trim()),
    };
    Some(color)
}

fn hex_color(value: &str) -> Option<Color> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let byte =
        |range: std::ops::Range<usize>| u8::from_str_radix(&hex[range], 16).ok();
    Some(Color::Rgb(byte(0..2)?, byte(2..4)?, byte(4..6)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Modifier;
    use ratatui::text::Span;

    fn theme(values: &[(&'static str, &str)]) -> Result<Theme, Error> {
        let toml = format!(
            "[tui.palette]\n{}\n",
            values
                .iter()
                .map(|(k, v)| format!("{k} = \"{v}\""))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let config = crate::config::Config::parse(&toml).unwrap();
        Theme::resolve(&crate::tui::themes::palette(
            &config.tui.palette,
            crate::tui::themes::DEFAULT_THEME,
        ))
    }

    #[test]
    fn named_and_hex_colors_resolve() {
        assert_eq!(parse_color("yellow"), Some(Color::Yellow));
        assert_eq!(parse_color("Dark Gray"), Some(Color::DarkGray));
        assert_eq!(parse_color("light_blue"), Some(Color::LightBlue));
        assert_eq!(parse_color("#00AAAA"), Some(Color::Rgb(0, 0xAA, 0xAA)));
        assert_eq!(parse_color("#ff00aa"), Some(Color::Rgb(0xFF, 0, 0xAA)));
    }

    #[test]
    fn bad_colors_are_rejected() {
        assert_eq!(parse_color("broun"), None);
        assert_eq!(parse_color("#00"), None);
        assert_eq!(parse_color("#00AAZZ"), None);
    }

    #[test]
    fn default_selection_bar_is_true_black_on_amber() {
        let bar = theme(&[]).unwrap().selection_bar;
        assert_eq!(bar.fg, Some(Color::Rgb(0, 0, 0)));
        assert_eq!(bar.bg, Some(Color::Rgb(0xff, 0xd7, 0x5f)));
    }

    #[test]
    fn resolve_names_the_offending_key() {
        let err = theme(&[("remark", "broun")]).unwrap_err().to_string();
        assert!(err.contains("tui.palette.remark"), "got {err}");
        assert!(theme(&[("answer", "#00ff00")]).is_ok());
    }

    #[test]
    fn task_status_colors_default_to_truecolor_and_can_be_overridden() {
        let defaults = theme(&[]).unwrap();
        assert_eq!(defaults.task_draft.fg, Some(Color::Rgb(0x9e, 0x9e, 0x9e)));
        assert_eq!(defaults.task_ready.fg, Some(Color::Rgb(0x5f, 0x87, 0xff)));
        assert_eq!(
            defaults.task_in_progress.fg,
            Some(Color::Rgb(0xff, 0xd7, 0x5f))
        );
        assert_eq!(
            defaults.task_approval.fg,
            Some(Color::Rgb(0xff, 0x5f, 0xd7))
        );
        assert_eq!(defaults.task_blocked.fg, Some(Color::Rgb(0xff, 0x5f, 0x5f)));
        assert_eq!(defaults.task_done.fg, Some(Color::Rgb(0x9e, 0x9e, 0x9e)));
        assert_eq!(defaults.task_dropped.fg, Some(Color::Rgb(0x6c, 0x6c, 0x6c)));

        let custom = theme(&[
            ("task_draft", "#010203"),
            ("task_ready", "#040506"),
            ("task_in_progress", "#070809"),
            ("task_approval", "#0a0b0c"),
            ("task_blocked", "#0d0e0f"),
            ("task_done", "#101112"),
            ("task_dropped", "#131415"),
        ])
        .unwrap();
        assert_eq!(custom.task_draft.fg, Some(Color::Rgb(1, 2, 3)));
        assert_eq!(custom.task_ready.fg, Some(Color::Rgb(4, 5, 6)));
        assert_eq!(custom.task_in_progress.fg, Some(Color::Rgb(7, 8, 9)));
        assert_eq!(custom.task_approval.fg, Some(Color::Rgb(10, 11, 12)));
        assert_eq!(custom.task_blocked.fg, Some(Color::Rgb(13, 14, 15)));
        assert_eq!(custom.task_done.fg, Some(Color::Rgb(16, 17, 18)));
        assert_eq!(custom.task_dropped.fg, Some(Color::Rgb(19, 20, 21)));
    }

    /// The code points of the glyphs, with the East Asian Width (UAX #11)
    /// each was checked against: all Neutral. Wide (W, F) is two cells
    /// everywhere, and Ambiguous (A) is two in the fonts of a CJK locale
    /// (`unicodedata.east_asian_width` tells which). A new glyph goes in
    /// here with its value; `unicode-width` alone doesn't tell A from N.
    const NEUTRAL: [char; ICONS_LEN] =
        ['?', '◉', '▪', '∆', '⊤', '◊', '↩', '!', '⊘', '✓', '⊗'];

    #[test]
    fn icons_are_one_cell_wide() {
        for icon in ICONS {
            let mut chars = icon.glyph.chars();
            let glyph = chars.next().expect("a glyph");
            assert!(
                chars.next().is_none(),
                "{:?} is more than one character",
                icon.glyph
            );
            // `Span::width` is `unicode_width::UnicodeWidthStr::width`.
            assert_eq!(Span::raw(icon.glyph).width(), 1, "U+{:04X}", glyph as u32);
            assert!(
                NEUTRAL.contains(&glyph),
                "U+{:04X} is not known to be East Asian Neutral; look it up \
                 before it becomes an icon",
                glyph as u32
            );
            assert!(!icon.legend.is_empty(), "{glyph} has no legend");
        }
    }

    #[test]
    fn every_task_state_has_its_own_icon() {
        // One glyph each, none shared, and each state finds its own row.
        let mut glyphs: Vec<&str> = ICONS.iter().map(|icon| icon.glyph).collect();
        glyphs.sort_unstable();
        glyphs.dedup();
        assert_eq!(glyphs.len(), ICONS.len());
        for icon in &ICONS {
            assert_eq!(icon.state.icon(), icon, "{}", icon.legend);
        }
        // Whatever a task is, its state is in the table.
        for status in [
            Status::Draft,
            Status::Ready,
            Status::InProgress,
            Status::Approval,
            Status::Blocked,
            Status::Done,
            Status::Dropped,
        ] {
            for stage in [
                None,
                Some(Stage::Implement),
                Some(Stage::Verify),
                Some(Stage::Review),
                Some(Stage::Fix),
            ] {
                for approved in [false, true] {
                    let state = TaskState::of(status, stage, approved);
                    assert_eq!(state.icon().state, state);
                    assert_eq!(state.status(), status);
                }
            }
        }
        // The eleven states of the pipeline, no more.
        let states: Vec<TaskState> = ICONS.iter().map(|icon| icon.state).collect();
        for state in [
            TaskState::Draft,
            TaskState::ApprovedDraft,
            TaskState::Ready,
            TaskState::Stage(Stage::Implement),
            TaskState::Stage(Stage::Verify),
            TaskState::Stage(Stage::Review),
            TaskState::Stage(Stage::Fix),
            TaskState::Approval,
            TaskState::Blocked,
            TaskState::Done,
            TaskState::Dropped,
        ] {
            assert_eq!(
                states.iter().filter(|&&s| s == state).count(),
                1,
                "{state:?}"
            );
        }
    }

    #[test]
    fn rows_name_their_state() {
        // Only a draft wears the approval; the stage only counts in progress.
        assert_eq!(
            TaskState::parse("draft", true),
            Some(TaskState::ApprovedDraft)
        );
        assert_eq!(TaskState::parse("draft", false), Some(TaskState::Draft));
        assert_eq!(TaskState::parse("ready", true), Some(TaskState::Ready));
        assert_eq!(
            TaskState::parse("in-progress/verify", false),
            Some(TaskState::Stage(Stage::Verify))
        );
        assert_eq!(
            TaskState::parse("in-progress", false),
            Some(TaskState::Stage(Stage::Implement)),
            "no stage reads as the first"
        );
        assert_eq!(
            TaskState::parse("approval/review", false),
            Some(TaskState::Approval)
        );
        assert_eq!(TaskState::parse("done", false), Some(TaskState::Done));
        assert_eq!(TaskState::parse("dropped", false), Some(TaskState::Dropped));
        assert_eq!(TaskState::parse("queued", false), None, "an unknown status");
    }

    #[test]
    fn icons_wear_the_status_colors() {
        let theme = theme(&[]).unwrap();
        // An approved draft keeps the color of the `approved` word it
        // replaces, not the gray of a draft that still waits.
        let color = |state| theme.task_style(state).fg;
        assert_eq!(color(TaskState::ApprovedDraft), theme.checkbox_done.fg);
        assert_eq!(color(TaskState::Draft), theme.task_draft.fg);
        assert_eq!(color(TaskState::Ready), theme.task_ready.fg);
        for stage in [Stage::Implement, Stage::Verify, Stage::Review, Stage::Fix] {
            assert_eq!(color(TaskState::Stage(stage)), theme.task_in_progress.fg);
        }
        assert_eq!(color(TaskState::Approval), theme.task_approval.fg);
        assert_eq!(color(TaskState::Blocked), theme.task_blocked.fg);
        assert_eq!(color(TaskState::Done), theme.task_done.fg);
        assert_eq!(color(TaskState::Dropped), theme.task_dropped.fg);
        // Closed tasks are dim, as their dots were; open ones are not.
        for icon in ICONS {
            let dim = theme
                .task_style(icon.state)
                .add_modifier
                .contains(Modifier::DIM);
            assert_eq!(
                dim,
                matches!(icon.state, TaskState::Done | TaskState::Dropped),
                "{}",
                icon.legend
            );
        }
    }

    #[test]
    fn message_kinds_have_colors_with_report_and_question_standing_out() {
        let theme = theme(&[]).unwrap();
        let report = theme.message_kind_style(MessageKind::Report);
        let question = theme.message_kind_style(MessageKind::Question);
        let prompt = theme.message_kind_style(MessageKind::Prompt);
        let note = theme.message_kind_style(MessageKind::Note);
        assert_eq!(report.fg, theme.checkbox_done.fg);
        assert_eq!(question.fg, theme.task_approval.fg);
        assert_eq!(
            theme.message_kind_style(MessageKind::Answer).fg,
            theme.answer.fg
        );
        assert_eq!(prompt.fg, theme.muted.fg);
        assert_eq!(note.fg, theme.muted.fg);
        assert!(report.add_modifier.contains(Modifier::BOLD));
        assert!(question.add_modifier.contains(Modifier::BOLD));
        assert_ne!(report.fg, prompt.fg);
        assert_ne!(question.fg, prompt.fg);
    }
}

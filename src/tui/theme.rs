//! The effective palette (a built-in theme layered under `specdev.toml`'s
//! `[tui.palette]`) resolved into ratatui styles. Color strings are
//! validated here, not in `config`, so a typo fails at `specdev tui`
//! startup with the offending key named.

use ratatui::style::{Color, Style};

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
}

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
}

//! Built-in TUI themes, embedded in the binary, and the user's theme choice
//! in `~/.specdev/tui.toml`.
//!
//! A theme is a flat TOML table of the same 18 palette keys `specdev.toml`
//! accepts. The effective palette layers three sources: the project's
//! `[tui.palette]` keys first, then the chosen built-in theme, then
//! `themes/default.toml` for anything still unset.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::config::{Palette, RawPalette};

/// The theme used when `tui.toml` is absent or names an unknown theme.
pub const DEFAULT_THEME: &str = "default";

/// The user's TUI settings, in `~/.specdev/tui.toml`.
pub const SETTINGS_FILE: &str = "tui.toml";

/// Every built-in theme, in picker order: its name and its embedded TOML.
pub const BUILTIN: &[(&str, &str)] = &[
    ("default", include_str!("../../themes/default.toml")),
    ("light", include_str!("../../themes/light.toml")),
    (
        "high-contrast",
        include_str!("../../themes/high-contrast.toml"),
    ),
    ("calm", include_str!("../../themes/calm.toml")),
];

/// Whether `name` is one of [`BUILTIN`].
pub fn is_builtin(name: &str) -> bool {
    BUILTIN.iter().any(|(builtin, _)| *builtin == name)
}

/// A built-in theme's raw palette (every key optional while parsing), or
/// `None` when no theme has that name.
pub fn raw(name: &str) -> Option<RawPalette> {
    let (_, text) = BUILTIN.iter().find(|(builtin, _)| *builtin == name)?;
    let raw = toml::from_str(text)
        .unwrap_or_else(|error| panic!("bundled theme `{name}`: {error}"));
    Some(raw)
}

/// The default theme's raw palette; every key is set.
pub(crate) fn default_raw() -> RawPalette {
    raw(DEFAULT_THEME).expect("the default theme is bundled")
}

/// Today's palette, parsed from `themes/default.toml`.
pub(crate) fn default_palette() -> Palette {
    default_raw().into()
}

/// The effective palette: `user` keys win, then `theme` (an unknown name
/// falls back to `default`), then the default theme's own keys.
pub fn palette(user: &RawPalette, theme: &str) -> Palette {
    let chosen = raw(theme).unwrap_or_default();
    layer(user.clone(), chosen)
}

/// Layering itself, without a name lookup, so tests can supply a partial
/// theme.
pub(crate) fn layer(user: RawPalette, theme: RawPalette) -> Palette {
    user.or(theme).or(default_raw()).into()
}

/// The user's `tui.toml`: one key, `theme`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub theme: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: DEFAULT_THEME.to_string(),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawSettings {
    theme: Option<String>,
}

#[derive(Serialize)]
struct SavedSettings<'a> {
    theme: &'a str,
}

impl Settings {
    /// Load `~/.specdev/tui.toml`. A missing file is the default theme; an
    /// unknown theme or a malformed file also falls back to `default` and
    /// returns a warning for the status bar. Startup never fails on it.
    pub fn load() -> (Self, Option<String>) {
        Self::load_from(&specdev_api::paths::home())
    }

    /// [`Settings::load`] against an explicit `~/.specdev` directory.
    pub fn load_from(dir: &Path) -> (Self, Option<String>) {
        let path = Self::path(dir);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return (Self::default(), None);
            }
            Err(error) => {
                return (
                    Self::default(),
                    Some(format!("{}: {error}", path.display())),
                );
            }
        };
        let raw: RawSettings = match toml::from_str(&text) {
            Ok(raw) => raw,
            Err(error) => {
                return (
                    Self::default(),
                    Some(format!("{}: {error}", path.display())),
                );
            }
        };
        let theme = raw.theme.unwrap_or_else(|| DEFAULT_THEME.to_string());
        if !is_builtin(&theme) {
            let warning = format!(
                "{}: unknown theme `{theme}`; using {DEFAULT_THEME}",
                path.display()
            );
            return (Self::default(), Some(warning));
        }
        (Self { theme }, None)
    }

    /// Write the whole file under `~/.specdev`, creating the directory if
    /// needed.
    pub fn save(&self) -> Result<(), Error> {
        self.save_to(&specdev_api::paths::home())
    }

    /// [`Settings::save`] against an explicit `~/.specdev` directory.
    pub fn save_to(&self, dir: &Path) -> Result<(), Error> {
        fs::create_dir_all(dir)?;
        let path = Self::path(dir);
        let text = toml::to_string(&SavedSettings { theme: &self.theme }).map_err(
            |error| Error::Config(format!("{}: {error}", path.display())),
        )?;
        fs::write(path, text)?;
        Ok(())
    }

    /// Where the file lives under `dir`.
    pub fn path(dir: &Path) -> PathBuf {
        dir.join(SETTINGS_FILE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::theme::Theme;
    use tempfile::TempDir;

    /// Every raw key with its name, so completeness is checked in one place.
    fn keys(raw: &RawPalette) -> [(&'static str, &Option<String>); 18] {
        [
            ("heading", &raw.heading),
            ("muted", &raw.muted),
            ("frontmatter", &raw.frontmatter),
            ("code", &raw.code),
            ("checkbox_done", &raw.checkbox_done),
            ("checkbox_open", &raw.checkbox_open),
            ("remark", &raw.remark),
            ("answer", &raw.answer),
            ("selection", &raw.selection),
            ("dialog", &raw.dialog),
            ("border", &raw.border),
            ("task_draft", &raw.task_draft),
            ("task_ready", &raw.task_ready),
            ("task_in_progress", &raw.task_in_progress),
            ("task_approval", &raw.task_approval),
            ("task_blocked", &raw.task_blocked),
            ("task_done", &raw.task_done),
            ("task_dropped", &raw.task_dropped),
        ]
    }

    #[test]
    fn every_builtin_theme_parses_completely_and_resolves() {
        let names: Vec<_> = BUILTIN.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["default", "light", "high-contrast", "calm"]);

        for (name, text) in BUILTIN {
            let raw: RawPalette = toml::from_str(text)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            for (key, value) in keys(&raw) {
                assert!(value.is_some(), "{name}: missing {key}");
            }
            let palette = palette(&RawPalette::default(), name);
            Theme::resolve(&palette)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(is_builtin(name));
        }
        assert!(raw("no-such-theme").is_none());
        assert!(!is_builtin("no-such-theme"));
    }

    #[test]
    fn default_theme_is_the_old_hardcoded_palette() {
        let d = Palette::default();
        assert_eq!(d.heading, "#ffd75f");
        assert_eq!(d.muted, "#9e9e9e");
        assert_eq!(d.frontmatter, "#87afaf");
        assert_eq!(d.code, "#d7afff");
        assert_eq!(d.checkbox_done, "#5fff87");
        assert_eq!(d.checkbox_open, "#ffaf00");
        assert_eq!(d.remark, "#ff875f");
        assert_eq!(d.answer, "#5fd7ff");
        assert_eq!(d.selection, "#ffd75f");
        assert_eq!(d.dialog, "#5fafff");
        assert_eq!(d.border, "#6c6c6c");
        assert_eq!(d.task_draft, "#9e9e9e");
        assert_eq!(d.task_ready, "#5f87ff");
        assert_eq!(d.task_in_progress, "#ffd75f");
        assert_eq!(d.task_approval, "#ff5fd7");
        assert_eq!(d.task_blocked, "#ff5f5f");
        assert_eq!(d.task_done, "#9e9e9e");
        assert_eq!(d.task_dropped, "#6c6c6c");
        assert_eq!(
            palette(&RawPalette::default(), DEFAULT_THEME),
            Palette::default()
        );
    }

    #[test]
    fn user_keys_win_then_theme_then_default() {
        let user = RawPalette {
            heading: Some("#010203".to_string()),
            ..RawPalette::default()
        };
        let theme = RawPalette {
            muted: Some("#040506".to_string()),
            ..RawPalette::default()
        };
        let p = layer(user, theme);
        assert_eq!(p.heading, "#010203", "user key wins");
        assert_eq!(p.muted, "#040506", "theme key beats default");
        assert_eq!(
            p.code,
            default_raw().code.unwrap(),
            "unset everywhere falls back to default"
        );

        // A real theme with no user overrides supplies its own keys.
        let light = raw("light").unwrap();
        let p = palette(&RawPalette::default(), "light");
        assert_eq!(p.heading, light.heading.unwrap());
        assert_eq!(
            palette(&RawPalette::default(), "no-such-theme"),
            Palette::default(),
            "an unknown theme is the default theme"
        );
    }

    #[test]
    fn missing_settings_file_means_the_default_theme() {
        let tmp = TempDir::new().unwrap();
        assert_eq!(Settings::load_from(tmp.path()), (Settings::default(), None));
    }

    #[test]
    fn unknown_theme_falls_back_with_a_warning() {
        let tmp = TempDir::new().unwrap();
        fs::write(Settings::path(tmp.path()), "theme = \"solarized\"\n").unwrap();
        let (settings, warning) = Settings::load_from(tmp.path());
        assert_eq!(settings, Settings::default());
        let warning = warning.expect("an unknown theme warns");
        assert!(warning.contains("solarized"), "{warning}");
        assert!(warning.contains(DEFAULT_THEME), "{warning}");
    }

    #[test]
    fn malformed_settings_file_falls_back_with_a_warning() {
        let tmp = TempDir::new().unwrap();
        fs::write(Settings::path(tmp.path()), "theme = \n").unwrap();
        let (settings, warning) = Settings::load_from(tmp.path());
        assert_eq!(settings, Settings::default());
        assert!(warning.is_some(), "a malformed file warns");
    }

    #[test]
    fn settings_save_then_load_round_trips() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("specdev-home");
        let settings = Settings {
            theme: "calm".to_string(),
        };
        settings.save_to(&dir).unwrap();
        assert!(Settings::path(&dir).is_file(), "the directory is created");
        assert_eq!(Settings::load_from(&dir), (settings, None));

        // Saving replaces the file rather than appending a second key.
        let replacement = Settings {
            theme: "light".to_string(),
        };
        replacement.save_to(&dir).unwrap();
        assert_eq!(Settings::load_from(&dir), (replacement, None));
    }
}

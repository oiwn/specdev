//! `specdev.toml`: the per-project task contract, pipeline limits, acceptance
//! defaults, and quality thresholds. Missing file or keys fall back to defaults.

use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::Error;

pub const CONFIG_FILE: &str = "specdev.toml";

/// Written by `specdev init`. Must parse to exactly `Config::default()`.
pub const DEFAULT_TOML: &str = r##"# specdev project config.

[task]
# Sections every stored task body must have; `task new` creates them.
required_sections = ["Plan", "Acceptance"]
optional_sections = ["Summary", "Manual checks", "Context", "Findings", "Review", "Spec updates"]

[pipeline]
# Failed verifies (verify → fix) before a task is blocked; revisions don't count.
max_attempts = 3
# Tasks of one project that may be in progress at once; 0 = unlimited.
max_in_progress = 0

[acceptance]
# Acceptance items every task gets, e.g. ["cargo test"]. specdev never runs them.
default = []

[scope]
# Globs never flagged as out of scope, e.g. ["Cargo.lock"]. specs/ is always allowed.
always_allowed = []

[quality]
# Threshold violations are warnings; true makes them errors.
errors = false
# Flag Markdown tables and ASCII box diagrams in specs, tracks, and CHANGELOG.md.
forbid_tables = false

# Per file kind. Keys: max_lines, max_words.
# Omitted keys keep these defaults; 0 turns a limit off.
# max_words catches soft-wrapped files whose line count stays low.
[quality.track]
max_lines = 300
max_words = 3000

[quality.ctx]
max_lines = 120
max_words = 600

[quality.overview]
max_lines = 200
max_words = 1500

[quality.changelog]
max_lines = 400
max_words = 3000

[stats.rust]
# Hotspot flags for `specdev stats` (signal only; never a gate).
complexity_warn = 10
nesting_warn = 4
length_warn = 60

# [tui]
# confirm_delete = true        # ask y/n before `d` deletes a ^^^ remark
# confirm_quit = true          # ask y/n before `q` or Esc quits
# files_width = 32             # files pane columns (clamped 20-60 and to half the screen)
# gutter = true                # source line numbers in the view (hidden under 60 columns)

# [tui.palette]
# Colors for `specdev tui`: names (yellow, light red, dark gray, ...) or
# #rrggbb. Copy only the keys you change; unknown keys are rejected.
# heading = "#ffd75f"          # headings and group headers
# muted = "#9e9e9e"            # chrome, status bar, task ids
# frontmatter = "#87afaf"
# code = "#d7afff"
# checkbox_done = "#5fff87"
# checkbox_open = "#ffaf00"
# remark = "#ff875f"           # ^^^ blocks (border and text)
# answer = "#5fd7ff"           # &&& blocks (border and text)
# selection = "#ffd75f"        # cursor bar (black text on it) and focus border
# dialog = "#5fafff"           # the comment modal
# border = "#6c6c6c"           # pane borders
# task_draft = "#9e9e9e"       # stored-task status dots
# task_ready = "#5f87ff"
# task_in_progress = "#ffd75f"
# task_approval = "#ff5fd7"
# task_blocked = "#ff5f5f"
# task_done = "#9e9e9e"        # done and dropped dots are also dimmed
# task_dropped = "#6c6c6c"
"##;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub task: TaskDef,
    pub pipeline: Pipeline,
    pub acceptance: Acceptance,
    pub scope: ScopeConfig,
    pub quality: Quality,
    pub stats: Stats,
    pub log: Log,
    pub tui: Tui,
    /// Removed keys found (and ignored) in the file, e.g. `quality.grade`.
    #[serde(skip)]
    pub legacy: Vec<String>,
}

/// Default width of the files pane in columns (`[tui] files_width`).
pub const FILES_WIDTH_DEFAULT: u16 = 32;
/// Narrowest the files pane gets, whatever `[tui] files_width` says.
pub const FILES_WIDTH_MIN: u16 = 20;
/// Widest the files pane gets, whatever `[tui] files_width` says.
pub const FILES_WIDTH_MAX: u16 = 60;

/// `[tui]`: the `specdev tui` viewer. Colors are names (`yellow`) or
/// `#rrggbb`; unknown keys and colors fail loudly at startup.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "RawTui")]
pub struct Tui {
    /// `[tui.palette]` exactly as written, so keys it leaves out can come
    /// from the chosen built-in theme (see `tui::themes`).
    pub palette: RawPalette,
    /// Ask y/n before `d` deletes a `^^^` remark.
    pub confirm_delete: bool,
    /// Ask y/n before `q` or Esc quits.
    pub confirm_quit: bool,
    /// Files pane width in columns, clamped to 20–60 and at most half the
    /// terminal.
    pub files_width: u16,
    /// Show the source-line gutter in the view when it is wide enough.
    pub gutter: bool,
}

impl Default for Tui {
    fn default() -> Self {
        Self::from(RawTui::default())
    }
}

/// Palette keys → color strings; the viewer resolves them to styles.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "RawPalette")]
pub struct Palette {
    pub heading: String,
    pub muted: String,
    pub frontmatter: String,
    pub code: String,
    pub checkbox_done: String,
    pub checkbox_open: String,
    pub remark: String,
    pub answer: String,
    pub selection: String,
    pub dialog: String,
    pub border: String,
    pub task_draft: String,
    pub task_ready: String,
    pub task_in_progress: String,
    pub task_approval: String,
    pub task_blocked: String,
    pub task_done: String,
    pub task_dropped: String,
}

impl Default for Palette {
    fn default() -> Self {
        // The colors live in themes/default.toml, so the viewer and the
        // built-in theme table can never drift apart.
        crate::tui::themes::default_palette()
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawTui {
    palette: RawPalette,
    confirm_delete: Option<bool>,
    confirm_quit: Option<bool>,
    files_width: Option<u16>,
    gutter: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RawPalette {
    pub(crate) heading: Option<String>,
    pub(crate) muted: Option<String>,
    pub(crate) frontmatter: Option<String>,
    pub(crate) code: Option<String>,
    pub(crate) checkbox_done: Option<String>,
    pub(crate) checkbox_open: Option<String>,
    pub(crate) remark: Option<String>,
    pub(crate) answer: Option<String>,
    pub(crate) selection: Option<String>,
    pub(crate) dialog: Option<String>,
    pub(crate) border: Option<String>,
    pub(crate) task_draft: Option<String>,
    pub(crate) task_ready: Option<String>,
    pub(crate) task_in_progress: Option<String>,
    pub(crate) task_approval: Option<String>,
    pub(crate) task_blocked: Option<String>,
    pub(crate) task_done: Option<String>,
    pub(crate) task_dropped: Option<String>,
}

impl From<RawTui> for Tui {
    fn from(raw: RawTui) -> Self {
        Self {
            palette: raw.palette,
            confirm_delete: raw.confirm_delete.unwrap_or(true),
            confirm_quit: raw.confirm_quit.unwrap_or(true),
            files_width: raw.files_width.unwrap_or(FILES_WIDTH_DEFAULT),
            gutter: raw.gutter.unwrap_or(true),
        }
    }
}

impl From<RawPalette> for Palette {
    fn from(raw: RawPalette) -> Self {
        let d = crate::tui::themes::default_raw();
        let pick = |v: Option<String>, d: Option<String>| {
            v.or(d).expect("the default theme sets every palette key")
        };
        Self {
            heading: pick(raw.heading, d.heading),
            muted: pick(raw.muted, d.muted),
            frontmatter: pick(raw.frontmatter, d.frontmatter),
            code: pick(raw.code, d.code),
            checkbox_done: pick(raw.checkbox_done, d.checkbox_done),
            checkbox_open: pick(raw.checkbox_open, d.checkbox_open),
            remark: pick(raw.remark, d.remark),
            answer: pick(raw.answer, d.answer),
            selection: pick(raw.selection, d.selection),
            dialog: pick(raw.dialog, d.dialog),
            border: pick(raw.border, d.border),
            task_draft: pick(raw.task_draft, d.task_draft),
            task_ready: pick(raw.task_ready, d.task_ready),
            task_in_progress: pick(raw.task_in_progress, d.task_in_progress),
            task_approval: pick(raw.task_approval, d.task_approval),
            task_blocked: pick(raw.task_blocked, d.task_blocked),
            task_done: pick(raw.task_done, d.task_done),
            task_dropped: pick(raw.task_dropped, d.task_dropped),
        }
    }
}

impl RawPalette {
    /// Keys set in `self` win; the rest come from `fallback`.
    pub(crate) fn or(self, fallback: RawPalette) -> RawPalette {
        RawPalette {
            heading: self.heading.or(fallback.heading),
            muted: self.muted.or(fallback.muted),
            frontmatter: self.frontmatter.or(fallback.frontmatter),
            code: self.code.or(fallback.code),
            checkbox_done: self.checkbox_done.or(fallback.checkbox_done),
            checkbox_open: self.checkbox_open.or(fallback.checkbox_open),
            remark: self.remark.or(fallback.remark),
            answer: self.answer.or(fallback.answer),
            selection: self.selection.or(fallback.selection),
            dialog: self.dialog.or(fallback.dialog),
            border: self.border.or(fallback.border),
            task_draft: self.task_draft.or(fallback.task_draft),
            task_ready: self.task_ready.or(fallback.task_ready),
            task_in_progress: self.task_in_progress.or(fallback.task_in_progress),
            task_approval: self.task_approval.or(fallback.task_approval),
            task_blocked: self.task_blocked.or(fallback.task_blocked),
            task_done: self.task_done.or(fallback.task_done),
            task_dropped: self.task_dropped.or(fallback.task_dropped),
        }
    }
}

/// `[log]`: the call log in `~/.specdev/logs/` (see `specdev_api::calllog`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Log {
    /// Record every specdev call in this project; on by default.
    pub calls: bool,
}

impl Default for Log {
    fn default() -> Self {
        Self { calls: true }
    }
}

/// `specdev stats` thresholds. Signal only: hotspots are flagged in output,
/// never enforced.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Stats {
    pub rust: StatsRust,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StatsRust {
    /// Cyclomatic complexity at (and above) which a fn is a hotspot.
    pub complexity_warn: u32,
    /// Nesting depth at (and above) which a fn is a hotspot.
    pub nesting_warn: u32,
    /// Body length in lines at (and above) which a fn is a hotspot.
    pub length_warn: u32,
}

impl Default for StatsRust {
    fn default() -> Self {
        Self {
            complexity_warn: 10,
            nesting_warn: 4,
            length_warn: 60,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TaskDef {
    pub required_sections: Vec<String>,
    pub optional_sections: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pipeline {
    pub max_attempts: u32,
    /// Tasks of one project that may be in progress at once; 0 = unlimited.
    pub max_in_progress: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Acceptance {
    pub default: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScopeConfig {
    /// Globs that are never out of scope (on top of `specs/`).
    pub always_allowed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "RawQuality")]
pub struct Quality {
    /// Report threshold violations as errors instead of warnings.
    pub errors: bool,
    /// Flag Markdown tables and ASCII box diagrams.
    pub forbid_tables: bool,
    /// Open track files in `specs/tracks/`.
    pub track: Limits,
    pub ctx: Limits,
    pub overview: Limits,
    pub changelog: Limits,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub max_lines: Option<usize>,
    pub max_words: Option<usize>,
}

impl Limits {
    fn size(max_lines: usize, max_words: usize) -> Self {
        Self {
            max_lines: Some(max_lines),
            max_words: Some(max_words),
        }
    }

    /// Keys set here win; the rest come from `defaults`.
    fn or(self, defaults: Self) -> Self {
        Self {
            max_lines: self.max_lines.or(defaults.max_lines),
            max_words: self.max_words.or(defaults.max_words),
        }
    }
}

/// `[quality]` as written: a kind's table may set only some keys, and the
/// others keep their defaults (instead of becoming "no limit").
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawQuality {
    errors: bool,
    forbid_tables: bool,
    track: Limits,
    ctx: Limits,
    overview: Limits,
    changelog: Limits,
}

impl From<RawQuality> for Quality {
    fn from(raw: RawQuality) -> Self {
        let d = Quality::default();
        Self {
            errors: raw.errors,
            forbid_tables: raw.forbid_tables,
            track: raw.track.or(d.track),
            ctx: raw.ctx.or(d.ctx),
            overview: raw.overview.or(d.overview),
            changelog: raw.changelog.or(d.changelog),
        }
    }
}

impl Default for TaskDef {
    fn default() -> Self {
        let strings =
            |items: &[&str]| items.iter().map(|s| s.to_string()).collect();
        Self {
            required_sections: strings(&["Plan", "Acceptance"]),
            optional_sections: strings(&[
                "Summary",
                "Manual checks",
                "Context",
                "Findings",
                "Review",
                "Spec updates",
            ]),
        }
    }
}

impl Default for Pipeline {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            max_in_progress: 0,
        }
    }
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            errors: false,
            forbid_tables: false,
            track: Limits::size(300, 3000),
            ctx: Limits::size(120, 600),
            overview: Limits::size(200, 1500),
            changelog: Limits::size(400, 3000),
        }
    }
}

impl Config {
    /// Load `<root>/specdev.toml`, or defaults when the file is absent.
    pub fn load(root: &Path) -> Result<Self, Error> {
        let path = root.join(CONFIG_FILE);
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(&path)?;
        Self::parse(&content)
            .map_err(|e| Error::Config(format!("{}: {e}", path.display())))
    }

    pub fn parse(content: &str) -> Result<Self, toml::de::Error> {
        let mut table: toml::Table = toml::from_str(content)?;
        let legacy = strip_legacy(&mut table);
        let mut config: Self = table.try_into()?;
        config.legacy = legacy;
        Ok(config)
    }
}

/// Keys that Markdown task files used, gone since tasks live in the store.
/// Older `specdev.toml` files still carry them: they are ignored, and
/// `check` warns so the operator can delete them.
const LEGACY_KEYS: &[(&str, &str)] = &[
    ("task", "extra_fields"),
    ("task", "explicit_only"),
    ("quality", "task"),
    ("quality", "grade"),
];

/// Remove the legacy keys from a parsed `specdev.toml`; returns their
/// dotted names in file order of `LEGACY_KEYS`.
fn strip_legacy(table: &mut toml::Table) -> Vec<String> {
    let mut found = Vec::new();
    for (section, key) in LEGACY_KEYS {
        if let Some(toml::Value::Table(inner)) = table.get_mut(*section)
            && inner.remove(*key).is_some()
        {
            found.push(format!("{section}.{key}"));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn legacy_task_file_keys_are_ignored_and_reported() {
        let config = Config::parse(
            "[task]\nextra_fields = []\nexplicit_only = true\n\
             [pipeline]\nmax_attempts = 5\n\
             [quality.task]\nmax_lines = 150\n\
             [quality.grade.tiny]\nmax_words = 300\n",
        )
        .unwrap();
        assert_eq!(config.pipeline.max_attempts, 5);
        assert_eq!(
            config.legacy,
            [
                "task.extra_fields",
                "task.explicit_only",
                "quality.task",
                "quality.grade"
            ]
        );
        assert!(Config::parse("[quality]\nbogus = 1\n").is_err());
    }

    #[test]
    fn default_toml_matches_default_config() {
        assert_eq!(Config::parse(DEFAULT_TOML).unwrap(), Config::default());
    }

    #[test]
    fn missing_keys_fall_back_to_defaults() {
        let c = Config::parse("[pipeline]\nmax_attempts = 5\n").unwrap();
        assert_eq!(c.pipeline.max_attempts, 5);
        assert_eq!(c.pipeline.max_in_progress, 0, "0 = unlimited");
        assert_eq!(c.task, TaskDef::default());
        assert_eq!(c.quality, Quality::default());
    }

    #[test]
    fn in_progress_limit_defaults_to_unlimited_and_is_a_setting() {
        assert_eq!(Config::default().pipeline.max_in_progress, 0);
        assert_eq!(Pipeline::default().max_in_progress, 0);
        let c = Config::parse("[pipeline]\nmax_in_progress = 2\n").unwrap();
        assert_eq!(c.pipeline.max_in_progress, 2);
        assert_eq!(
            c.pipeline.max_attempts, 3,
            "the other key keeps its default"
        );
        // A limit of one is the old single-task rule; zero is the default.
        assert_eq!(
            Config::parse("[pipeline]\nmax_in_progress = 1\n")
                .unwrap()
                .pipeline
                .max_in_progress,
            1
        );
        assert!(Config::parse("[pipeline]\nmax_in_progress = -1\n").is_err());
        assert!(Config::parse("[pipeline]\nmax_in_progress = 1.5\n").is_err());
    }

    #[test]
    fn call_log_defaults_on_and_can_be_turned_off() {
        assert!(Config::default().log.calls);
        assert!(!Config::parse("[log]\ncalls = false\n").unwrap().log.calls);
        assert!(Config::parse("[log]\nother = 1\n").is_err());
    }

    #[test]
    fn stored_task_contract_options_parse() {
        let c = Config::parse(
            "[task]\nrequired_sections = [\"Goal\"]\noptional_sections = [\"Review\"]\n\n[acceptance]\ndefault = [\"cargo test\"]\n",
        )
        .unwrap();
        assert_eq!(c.task.required_sections, ["Goal"]);
        assert_eq!(c.task.optional_sections, ["Review"]);
        assert_eq!(c.acceptance.default, ["cargo test"]);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(Config::parse("[pipeline]\nstages = [\"x\"]\n").is_err());
        assert!(Config::parse("[scope]\nallow = [\"x\"]\n").is_err());
    }

    #[test]
    fn quality_tables_keep_defaults_for_omitted_keys() {
        let c = Config::parse("[quality.changelog]\nmax_lines = 0\n").unwrap();
        assert_eq!(c.quality.changelog.max_lines, Some(0), "0 turns it off");
        assert_eq!(c.quality.changelog.max_words, Some(3000), "default kept");
        assert_eq!(c.quality.ctx, Quality::default().ctx);
        assert!(Config::parse("[quality]\nstrict = true\n").is_err());
    }

    #[test]
    fn scope_allowlist_parses() {
        let c =
            Config::parse("[scope]\nalways_allowed = [\"Cargo.lock\"]\n").unwrap();
        assert_eq!(c.scope.always_allowed, ["Cargo.lock"]);
        assert!(Config::default().scope.always_allowed.is_empty());
    }

    #[test]
    fn load_without_file_gives_defaults() {
        let tmp = TempDir::new().unwrap();
        assert_eq!(Config::load(tmp.path()).unwrap(), Config::default());
    }

    #[test]
    fn load_reports_path_on_error() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join(CONFIG_FILE), "[task\n").unwrap();
        let err = Config::load(tmp.path()).unwrap_err().to_string();
        assert!(err.contains(CONFIG_FILE), "got {err}");
    }

    #[test]
    fn tui_palette_defaults_and_overrides() {
        assert_eq!(Config::default().tui.palette, RawPalette::default());
        let c = Config::parse(
            "[tui.palette]\nremark = \"#ff0000\"\nanswer = \"light blue\"\ntask_ready = \"#123456\"\ntask_done = \"#abcdef\"\n",
        )
        .unwrap();
        let p = crate::tui::themes::palette(
            &c.tui.palette,
            crate::tui::themes::DEFAULT_THEME,
        );
        assert_eq!(p.remark, "#ff0000");
        assert_eq!(p.answer, "light blue");
        assert_eq!(p.task_ready, "#123456");
        assert_eq!(p.task_done, "#abcdef");
        assert_eq!(
            p.heading,
            Palette::default().heading,
            "unset keys keep defaults"
        );
        assert!(
            c.tui.palette.heading.is_none(),
            "the raw form keeps unset keys unset"
        );
    }

    #[test]
    fn tui_confirm_delete_defaults_on() {
        assert!(Config::default().tui.confirm_delete);
        assert!(
            Config::parse("[tui.palette]\nremark = \"red\"\n")
                .unwrap()
                .tui
                .confirm_delete
        );
        assert!(
            !Config::parse("[tui]\nconfirm_delete = false\n")
                .unwrap()
                .tui
                .confirm_delete
        );
    }

    #[test]
    fn tui_confirm_quit_defaults_on() {
        assert!(Config::default().tui.confirm_quit);
        assert!(
            Config::parse("[tui.palette]\nremark = \"red\"\n")
                .unwrap()
                .tui
                .confirm_quit
        );
        assert!(
            !Config::parse("[tui]\nconfirm_quit = false\n")
                .unwrap()
                .tui
                .confirm_quit
        );
    }

    #[test]
    fn tui_layout_defaults_and_reads_both_keys() {
        let tui = Config::default().tui;
        assert_eq!(tui.files_width, 32);
        assert!(tui.gutter);
        let c = Config::parse("[tui]\nfiles_width = 40\ngutter = false\n").unwrap();
        assert_eq!(c.tui.files_width, 40);
        assert!(!c.tui.gutter);
        assert!(c.tui.confirm_delete, "the other keys keep their defaults");
        // Wrong types or unknown values fail loudly like the rest of [tui].
        assert!(Config::parse("[tui]\nfiles_width = \"wide\"\n").is_err());
        assert!(Config::parse("[tui]\nfiles_width = -1\n").is_err());
        assert!(Config::parse("[tui]\ngutter = \"yes\"\n").is_err());
    }

    #[test]
    fn tui_palette_rejects_unknown_keys() {
        assert!(Config::parse("[tui.palette]\nremark_colour = \"red\"\n").is_err());
        assert!(Config::parse("[tui]\ntheme = \"dark\"\n").is_err());
    }
}

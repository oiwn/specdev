use std::cmp::Ordering;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use crate::Error;
use crate::diag::Diagnostic;

// The sources under `skills/` have the layout they install to: one folder
// per skill, `specdev/` with its `references/`.
const SKILL_MD: &str = include_str!("../skills/specdev/SKILL.md");
const EXAMPLES_MD: &str = include_str!("../skills/specdev/references/examples.md");
const CONFIG_MD: &str = include_str!("../skills/specdev/references/config.md");
const CLI_MD: &str = include_str!("../skills/specdev/references/cli.md");
const DECIDE_MD: &str = include_str!("../skills/decide/SKILL.md");
const CODE_HEALTH_MD: &str = include_str!("../skills/code-health/SKILL.md");
// The crew skills assume a herdr workspace, so they ship with that feature.
#[cfg(feature = "herdr")]
const ORCHESTRATOR_MD: &str = include_str!("../skills/orchestrator/SKILL.md");
#[cfg(feature = "herdr")]
const CREW_MD: &str = include_str!("../skills/crew/SKILL.md");
#[cfg(feature = "herdr")]
const WORKSPACE_MD: &str = include_str!("../skills/workspace/SKILL.md");
const META_FILENAME: &str = "specdev.meta";
const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const SPECDEV_FILES: &[(&str, &str)] = &[
    ("SKILL.md", SKILL_MD),
    ("references/examples.md", EXAMPLES_MD),
    ("references/config.md", CONFIG_MD),
    ("references/cli.md", CLI_MD),
];

/// One bundled skill: its directory name under `.agents/skills/` and its
/// files as `(relative path, bundled content)`.
pub struct BundledSkill {
    pub name: &'static str,
    files: &'static [(&'static str, &'static str)],
}

/// Every bundled skill — the core specdev skill plus the experimental ones
/// (0020). `install`, `check`, and `local_drift` all iterate this table;
/// a new skill drops in here and everywhere picks it up.
pub const SKILLS: &[BundledSkill] = &[
    BundledSkill {
        name: "specdev",
        files: SPECDEV_FILES,
    },
    BundledSkill {
        name: "decide",
        files: &[("SKILL.md", DECIDE_MD)],
    },
    BundledSkill {
        name: "code-health",
        files: &[("SKILL.md", CODE_HEALTH_MD)],
    },
    #[cfg(feature = "herdr")]
    BundledSkill {
        name: "orchestrator",
        files: &[("SKILL.md", ORCHESTRATOR_MD)],
    },
    #[cfg(feature = "herdr")]
    BundledSkill {
        name: "crew",
        files: &[("SKILL.md", CREW_MD)],
    },
    #[cfg(feature = "herdr")]
    BundledSkill {
        name: "workspace",
        files: &[("SKILL.md", WORKSPACE_MD)],
    },
];

#[cfg(test)]
fn core_skill() -> &'static BundledSkill {
    SKILLS
        .iter()
        .find(|s| s.name == "specdev")
        .expect("core skill bundled")
}

pub fn install(local: bool) -> Result<(), Error> {
    let (label, base) = if local {
        ("Local", PathBuf::from(".agents/skills"))
    } else {
        ("Global", home_dir().join(".agents/skills"))
    };
    let display = display_path(label, &base);

    let mut skills = Vec::new();
    for skill in SKILLS {
        skills.push(install_skill_to(&base.join(skill.name), skill)?);
    }

    let scope = ScopeInstall {
        label,
        display,
        skills,
    };
    print!("{}", render_install(&scope, &Palette::detect()));
    Ok(())
}

/// The core specdev skill at an exact directory (tests).
#[cfg(test)]
fn install_to(target: &Path) -> Result<InstallReport, Error> {
    install_skill_to(target, core_skill())
}

/// Install one skill, writing only files whose content differs, and report
/// what changed so the caller can summarize it.
fn install_skill_to(
    target: &Path,
    skill: &BundledSkill,
) -> Result<InstallReport, Error> {
    let was_installed = target.join("SKILL.md").exists();
    let previous = read_manifest_version(target);
    let mut added = 0;
    let mut changed = 0;

    for (rel, content) in skill.files {
        let path = target.join(rel);
        match fs::read_to_string(&path) {
            Ok(installed) if installed == *content => continue,
            Ok(_) => changed += 1,
            Err(_) => added += 1,
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, content)?;
    }
    write_manifest(target)?;

    let state = if !was_installed {
        InstallState::Installed
    } else if added + changed > 0 {
        InstallState::Updated
    } else {
        InstallState::Unchanged
    };
    // A fresh install has no previous state to compare against, so it only
    // reports the version.
    let counts = if was_installed {
        change_counts(added, changed)
    } else {
        String::new()
    };
    Ok(InstallReport {
        name: skill.name,
        state,
        detail: version_detail(&previous),
        counts,
    })
}

fn version_detail(previous: &Option<String>) -> String {
    match previous {
        Some(previous) if previous != CURRENT_VERSION => {
            format!("{previous} → {CURRENT_VERSION}")
        }
        _ => CURRENT_VERSION.to_string(),
    }
}

fn change_counts(added: usize, changed: usize) -> String {
    let mut parts = Vec::new();
    if added > 0 {
        parts.push(format!("{added} added"));
    }
    if changed > 0 {
        parts.push(format!("{changed} changed"));
    }
    parts.join(", ")
}

pub fn check() -> Result<(), Error> {
    let global_base = home_dir().join(".agents/skills");
    let local_base = PathBuf::from(".agents/skills");
    let global_display = display_path("Global", &global_base);
    let scopes = [
        ("Global", global_base, global_display),
        ("Local", local_base, ".agents/skills".to_string()),
    ];

    let mut reports = Vec::new();
    for (label, base, display) in scopes {
        let mut skills = Vec::new();
        for skill in SKILLS {
            let target = base.join(skill.name);
            let report = check_skill_at(&target, CURRENT_VERSION, skill)?;
            skills.push(SkillCheck {
                name: skill.name,
                installed: report.installed,
                files: report.files,
            });
        }
        reports.push(ScopeCheck {
            label,
            display,
            skills,
        });
    }

    print!("{}", render_check(&reports, &Palette::detect()));
    Ok(())
}

/// Per-file classification of one install target.
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum FileState {
    UpToDate,
    Stale,
    LocallyModified,
    NewerThanCurrent,
    UnknownOrigin,
    Missing,
}

#[derive(Debug)]
pub struct FileReport {
    pub path: String,
    pub state: FileState,
    pub installed_by: Option<String>,
}

#[derive(Debug)]
pub struct TargetReport {
    pub installed: bool,
    pub files: Vec<FileReport>,
}

#[cfg(test)]
fn check_at(target: &Path, current_version: &str) -> Result<TargetReport, Error> {
    check_skill_at(target, current_version, core_skill())
}

fn check_skill_at(
    target: &Path,
    current_version: &str,
    skill: &BundledSkill,
) -> Result<TargetReport, Error> {
    let manifest_version = read_manifest_version(target);
    let installed = target.join("SKILL.md").exists();

    let mut files = Vec::new();
    for (rel, bundled) in skill.files {
        let path = target.join(rel);
        let state = if !path.exists() {
            FileState::Missing
        } else {
            let installed_content = fs::read_to_string(&path)?;
            if installed_content == *bundled {
                FileState::UpToDate
            } else {
                match &manifest_version {
                    None => FileState::UnknownOrigin,
                    Some(v) => match cmp_version(v, current_version) {
                        Ordering::Less => FileState::Stale,
                        Ordering::Equal => FileState::LocallyModified,
                        Ordering::Greater => FileState::NewerThanCurrent,
                    },
                }
            }
        };
        files.push(FileReport {
            path: rel.to_string(),
            state,
            installed_by: manifest_version.clone(),
        });
    }

    Ok(TargetReport { installed, files })
}

fn write_manifest(target: &Path) -> Result<(), Error> {
    let content = format!("specdev_version={CURRENT_VERSION}\n");
    let path = target.join(META_FILENAME);
    // Reinstalling an unchanged skill must not touch any file, mtime included.
    if fs::read_to_string(&path).ok().as_deref() == Some(content.as_str()) {
        return Ok(());
    }
    fs::write(path, content)?;
    Ok(())
}

fn read_manifest_version(target: &Path) -> Option<String> {
    let content = fs::read_to_string(target.join(META_FILENAME)).ok()?;
    content
        .lines()
        .map(str::trim)
        .filter_map(|line| line.strip_prefix("specdev_version="))
        .map(str::trim)
        .find(|v| !v.is_empty())
        .map(str::to_string)
}

/// Compare two `X.Y.Z` (numeric) version strings component-wise, padding missing
/// components with 0. Non-numeric components are dropped.
fn cmp_version(a: &str, b: &str) -> Ordering {
    let pa = parse_parts(a);
    let pb = parse_parts(b);
    let len = pa.len().max(pb.len());
    for i in 0..len {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            Ordering::Equal => continue,
            ord => return ord,
        }
    }
    Ordering::Equal
}

fn parse_parts(s: &str) -> Vec<u64> {
    s.split('.').filter_map(|p| p.parse::<u64>().ok()).collect()
}

fn display_path(label: &str, base: &Path) -> String {
    if label != "Global" {
        return base.display().to_string();
    }
    let home = home_dir();
    match base.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => base.display().to_string(),
    }
}

/// ANSI palette for `skill check` and `skill install`: raw escapes, only when
/// stdout is a terminal and `NO_COLOR` is unset.
struct Palette {
    color: bool,
}

impl Palette {
    fn detect() -> Self {
        Palette {
            color: std::io::stdout().is_terminal()
                && std::env::var_os("NO_COLOR").is_none(),
        }
    }

    fn paint(&self, code: &str, text: &str) -> String {
        if self.color && !text.is_empty() {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    fn bold(&self, text: &str) -> String {
        self.paint("1", text)
    }

    fn green(&self, text: &str) -> String {
        self.paint("32", text)
    }

    fn yellow(&self, text: &str) -> String {
        self.paint("33", text)
    }

    fn red(&self, text: &str) -> String {
        self.paint("31", text)
    }

    fn dim(&self, text: &str) -> String {
        self.paint("2", text)
    }
}

#[derive(Clone, Copy)]
enum Tone {
    Ok,
    Action,
    Wrong,
    Absent,
}

impl Tone {
    fn paint(self, palette: &Palette, text: &str) -> String {
        match self {
            Tone::Ok => palette.green(text),
            Tone::Action => palette.yellow(text),
            Tone::Wrong => palette.red(text),
            Tone::Absent => palette.dim(text),
        }
    }
}

struct ScopeCheck {
    label: &'static str,
    display: String,
    skills: Vec<SkillCheck>,
}

struct SkillCheck {
    name: &'static str,
    installed: bool,
    files: Vec<FileReport>,
}

struct ScopeInstall {
    label: &'static str,
    display: String,
    skills: Vec<InstallReport>,
}

/// The outcome of installing one skill, with the version and change counts
/// already rendered so the layout can measure its columns first.
#[derive(Debug)]
struct InstallReport {
    name: &'static str,
    state: InstallState,
    detail: String,
    counts: String,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum InstallState {
    Installed,
    Updated,
    Unchanged,
}

impl InstallState {
    fn label(self) -> &'static str {
        match self {
            InstallState::Installed => "installed",
            InstallState::Updated => "updated",
            InstallState::Unchanged => "unchanged",
        }
    }

    fn tone(self) -> Tone {
        match self {
            InstallState::Installed | InstallState::Updated => Tone::Ok,
            InstallState::Unchanged => Tone::Absent,
        }
    }
}

/// A skill's presentation state, derived once so column widths can be
/// measured before anything is printed.
struct Row {
    name: &'static str,
    installed: bool,
    state: &'static str,
    tone: Tone,
    detail: String,
    files: Vec<FileRow>,
    needs_install: bool,
}

struct FileRow {
    path: String,
    state: &'static str,
    tone: Tone,
}

impl Row {
    fn new(skill: &SkillCheck) -> Self {
        if !skill.installed {
            return Row {
                name: skill.name,
                installed: false,
                state: "not installed",
                tone: Tone::Absent,
                detail: String::new(),
                files: Vec::new(),
                needs_install: true,
            };
        }

        let files: Vec<FileRow> = skill
            .files
            .iter()
            .filter(|file| file.state != FileState::UpToDate)
            .map(|file| FileRow {
                path: file.path.clone(),
                state: render_state(file),
                tone: tone_for(&file.state),
            })
            .collect();

        if files.is_empty() {
            let version = skill
                .files
                .iter()
                .find_map(|file| file.installed_by.clone())
                .unwrap_or_default();
            return Row {
                name: skill.name,
                installed: true,
                state: "up to date",
                tone: Tone::Ok,
                detail: version,
                files,
                needs_install: false,
            };
        }

        let (detail, needs_install) = summarize(&skill.files);
        Row {
            name: skill.name,
            installed: true,
            state: "needs update",
            tone: Tone::Action,
            detail,
            files,
            needs_install,
        }
    }
}

fn summarize(files: &[FileReport]) -> (String, bool) {
    let mut missing = 0;
    let mut stale = 0;
    let mut modified = 0;
    let mut newer = 0;
    let mut unknown = 0;
    for file in files {
        match file.state {
            FileState::Missing => missing += 1,
            FileState::Stale => stale += 1,
            FileState::LocallyModified => modified += 1,
            FileState::NewerThanCurrent => newer += 1,
            FileState::UnknownOrigin => unknown += 1,
            FileState::UpToDate => {}
        }
    }

    let mut parts = Vec::new();
    for (count, label) in [
        (missing, "missing"),
        (stale, "stale"),
        (modified, "modified"),
        (newer, "newer"),
        (unknown, "unknown"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {label}"));
        }
    }
    (parts.join(", "), missing + stale + modified + unknown > 0)
}

fn render_state(f: &FileReport) -> &'static str {
    match f.state {
        FileState::UpToDate => "up to date",
        FileState::Stale => "stale",
        FileState::LocallyModified => "modified",
        FileState::NewerThanCurrent => "newer than current",
        FileState::UnknownOrigin => "no version stamp",
        FileState::Missing => "missing",
    }
}

fn tone_for(state: &FileState) -> Tone {
    match state {
        FileState::UpToDate => Tone::Ok,
        FileState::Missing | FileState::Stale => Tone::Action,
        FileState::LocallyModified
        | FileState::NewerThanCurrent
        | FileState::UnknownOrigin => Tone::Wrong,
    }
}

fn install_command(label: &str) -> &'static str {
    match label {
        "Global" => "specdev skill install",
        _ => "specdev skill install --local",
    }
}

fn render_check(scopes: &[ScopeCheck], palette: &Palette) -> String {
    let rows: Vec<Vec<Row>> = scopes
        .iter()
        .map(|scope| scope.skills.iter().map(Row::new).collect())
        .collect();

    let name_width = rows
        .iter()
        .flatten()
        .map(|row| row.name.len())
        .max()
        .unwrap_or(0)
        + 1;
    let state_width = rows
        .iter()
        .flatten()
        .map(|row| row.state.len())
        .max()
        .unwrap_or(0)
        + 5;
    let label_width = scopes
        .iter()
        .map(|scope| scope.label.len())
        .max()
        .unwrap_or(0)
        + 2;
    let path_width = (2 + name_width + state_width).saturating_sub(label_width);
    let detail_width = rows
        .iter()
        .flatten()
        .map(|row| row.detail.len())
        .max()
        .unwrap_or(0)
        + 4;
    let file_width = rows
        .iter()
        .flatten()
        .flat_map(|row| &row.files)
        .map(|file| file.path.len())
        .max()
        .unwrap_or(0)
        + 3;

    let mut out = String::new();
    for (scope, scope_rows) in scopes.iter().zip(&rows) {
        let label = palette.bold(&format!("{:<label_width$}", scope.label));
        if !scope_rows.iter().any(|row| row.installed) {
            out.push_str(&label);
            out.push_str(&palette.bold(&format!("{:<path_width$}", scope.display)));
            out.push_str(&palette.dim("not installed"));
            out.push('\n');
            continue;
        }

        out.push_str(&label);
        out.push_str(&palette.bold(&scope.display));
        out.push('\n');

        // One install hint per scope, on its first skill that needs action.
        let hint_at = scope_rows.iter().position(|row| row.needs_install);
        for (index, row) in scope_rows.iter().enumerate() {
            let hint_here = hint_at == Some(index);
            out.push_str(&format!("  {:<name_width$}", row.name));
            let state = if row.detail.is_empty() && !hint_here {
                row.tone.paint(palette, row.state)
            } else {
                row.tone
                    .paint(palette, &format!("{:<state_width$}", row.state))
            };
            out.push_str(&state);

            if !row.detail.is_empty() {
                if hint_here {
                    out.push_str(&format!("{:<detail_width$}", row.detail));
                } else {
                    out.push_str(&row.detail);
                }
            } else if hint_here {
                out.push_str(&" ".repeat(detail_width));
            }
            if hint_here {
                out.push_str(
                    &palette.dim(&format!("run: {}", install_command(scope.label))),
                );
            }
            out.push('\n');

            for file in &row.files {
                out.push_str(&format!("      {:<file_width$}", file.path));
                out.push_str(&file.tone.paint(palette, file.state));
                out.push('\n');
            }
        }
    }
    out
}

fn render_install(scope: &ScopeInstall, palette: &Palette) -> String {
    let name_width = scope
        .skills
        .iter()
        .map(|skill| skill.name.len())
        .max()
        .unwrap_or(0)
        + 1;
    // The state column matches `skill check`, which sizes for "not installed",
    // so versions line up with check's detail column.
    let state_width = scope
        .skills
        .iter()
        .map(|skill| skill.state.label().len())
        .max()
        .unwrap_or(0)
        .max("not installed".len())
        + 5;
    let detail_width = scope
        .skills
        .iter()
        .map(|skill| skill.detail.chars().count())
        .max()
        .unwrap_or(0)
        + 3;
    let label_width = "Global".len().max("Local".len()) + 2;

    let mut out = String::new();
    out.push_str(&palette.bold(&format!("{:<label_width$}", scope.label)));
    out.push_str(&palette.bold(&scope.display));
    out.push('\n');
    for skill in &scope.skills {
        out.push_str(&format!("  {:<name_width$}", skill.name));
        out.push_str(
            &skill
                .state
                .tone()
                .paint(palette, &format!("{:<state_width$}", skill.state.label())),
        );
        if skill.counts.is_empty() {
            out.push_str(&skill.detail);
        } else {
            out.push_str(&format!("{:<detail_width$}", skill.detail));
            out.push_str(&skill.counts);
        }
        out.push('\n');
    }
    out
}

pub(crate) fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| Path::new(".").to_path_buf())
}

/// `skill-stale` warnings for a drifted local install (`.agents/skills/<name>`),
/// surfaced by `check` and `status` through `status::spec_diagnostics`. No
/// local install, or an unreadable one, stays silent: the drift only matters
/// where agents load the skill.
pub fn local_drift(root: &Path) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for skill in SKILLS {
        let target = root.join(".agents/skills").join(skill.name);
        if !target.join("SKILL.md").exists() {
            continue;
        }
        let Ok(report) = check_skill_at(&target, CURRENT_VERSION, skill) else {
            continue;
        };
        let reinstall = "run `specdev skill install --local`";
        for f in report
            .files
            .iter()
            .filter(|f| f.state != FileState::UpToDate)
        {
            let by = f.installed_by.as_deref().unwrap_or("?");
            let what = match f.state {
                FileState::Stale => format!(
                    "is stale (installed by specdev {by}, current is {CURRENT_VERSION}); {reinstall}"
                ),
                FileState::LocallyModified => {
                    format!(
                        "differs from the bundled skill; {reinstall} to overwrite"
                    )
                }
                FileState::NewerThanCurrent => format!(
                    "was installed by a newer specdev ({by}); reinstall the matching version after upgrading"
                ),
                FileState::UnknownOrigin => {
                    format!("has no version stamp; {reinstall}")
                }
                FileState::Missing => {
                    format!("is missing from the local skill; {reinstall}")
                }
                FileState::UpToDate => unreachable!("filtered above"),
            };
            out.push(Diagnostic::warning(
                target.join(&f.path),
                None,
                "skill-stale",
                format!("local skill file {what}"),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn creates_skill_file() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");

        install_to(&target).unwrap();

        let skill = target.join("SKILL.md");
        assert!(skill.exists());
        let content = std::fs::read_to_string(skill).unwrap();
        assert!(content.contains("name: specdev"));
        assert!(content.contains("^^^"));
        assert!(content.contains("&&&"));
    }

    #[test]
    fn creates_references_dir_with_examples() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");

        install_to(&target).unwrap();

        let examples = target.join("references/examples.md");
        assert!(examples.exists());
        let content = std::fs::read_to_string(examples).unwrap();
        assert!(content.contains("Example 1"));
        assert!(content.contains("Compression"));
    }

    #[test]
    fn installs_every_bundled_reference() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");

        install_to(&target).unwrap();

        // Whatever joins the core skill's file list ships verbatim.
        for (name, bundled) in SPECDEV_FILES {
            let path = target.join(name);
            let content = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(&content, bundled, "{name} installed verbatim");
        }
        let config =
            std::fs::read_to_string(target.join("references/config.md")).unwrap();
        assert!(config.contains("[quality.grade."), "got {config:?}");
        let cli =
            std::fs::read_to_string(target.join("references/cli.md")).unwrap();
        assert!(cli.contains("specdev task advance"), "got {cli:?}");
    }

    #[test]
    fn bundled_extras_carry_frontmatter() {
        assert!(DECIDE_MD.contains("name: decide"));
        assert!(DECIDE_MD.contains("specdev decide"));
        assert!(CODE_HEALTH_MD.contains("name: code-health"));
        assert!(CODE_HEALTH_MD.contains("specdev stats"));
    }

    #[test]
    fn installs_every_bundled_skill_under_its_own_dir() {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().join("skills");
        for skill in SKILLS {
            install_skill_to(&base.join(skill.name), skill).unwrap();
        }
        for skill in SKILLS {
            let target = base.join(skill.name);
            for (rel, bundled) in skill.files {
                let content = std::fs::read_to_string(target.join(rel))
                    .unwrap_or_else(|e| panic!("{}:{rel}: {e}", skill.name));
                assert_eq!(&content, bundled, "{}:{rel}", skill.name);
            }
            assert!(target.join(META_FILENAME).exists(), "{} meta", skill.name);
        }
    }

    #[test]
    fn crew_skills_ship_only_with_the_herdr_feature() {
        let names: Vec<_> = SKILLS.iter().map(|s| s.name).collect();
        for crew in ["orchestrator", "crew", "workspace"] {
            assert_eq!(names.contains(&crew), cfg!(feature = "herdr"), "{crew}");
        }
    }

    #[test]
    fn check_reports_a_missing_reference() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");

        install_to(&target).unwrap();
        std::fs::remove_file(target.join("references/config.md")).unwrap();

        let report = check_at(&target, CURRENT_VERSION).unwrap();
        let config = report
            .files
            .iter()
            .find(|f| f.path == "references/config.md")
            .unwrap();
        assert_eq!(config.state, FileState::Missing);
        let examples = report
            .files
            .iter()
            .find(|f| f.path == "references/examples.md")
            .unwrap();
        assert_eq!(examples.state, FileState::UpToDate);
    }

    #[test]
    fn local_drift_reports_only_real_drift() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        // No local install: silent.
        assert!(local_drift(root).is_empty());

        // Fresh install: silent — content is what matters, so an old stamp
        // alone (identical files) is not drift either.
        let target = root.join(".agents/skills/specdev");
        install_to(&target).unwrap();
        assert!(local_drift(root).is_empty());
        std::fs::write(target.join(META_FILENAME), "specdev_version=0.0.1\n")
            .unwrap();
        assert!(
            local_drift(root).is_empty(),
            "identical content with an old stamp is fine"
        );

        // Content differs and the stamp is older: stale, with the remedy.
        std::fs::write(target.join("SKILL.md"), "tampered\n").unwrap();
        let diags = local_drift(root);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code, "skill-stale");
        assert!(
            diags[0].file.ends_with("SKILL.md"),
            "got {}",
            diags[0].file.display()
        );
        assert!(
            diags[0].message.contains("is stale"),
            "got {}",
            diags[0].message
        );
        assert!(
            diags[0].message.contains("specdev skill install --local"),
            "got {}",
            diags[0].message
        );

        // Tampered content with the same version: locally modified.
        std::fs::write(
            target.join(META_FILENAME),
            format!("specdev_version={CURRENT_VERSION}\n"),
        )
        .unwrap();
        std::fs::write(target.join("SKILL.md"), "tampered\n").unwrap();
        let diags = local_drift(root);
        assert_eq!(diags.len(), 1);
        assert!(diags[0].message.contains("differs from the bundled skill"));

        // Restored content: silent again; a missing file says so.
        std::fs::write(target.join("SKILL.md"), SKILL_MD).unwrap();
        assert!(local_drift(root).is_empty());
        std::fs::remove_file(target.join("references/config.md")).unwrap();
        let diags = local_drift(root);
        assert_eq!(diags.len(), 1);
        assert!(diags[0].message.contains("is missing"));
    }

    #[test]
    fn install_writes_manifest_with_version() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");

        install_to(&target).unwrap();

        let meta = std::fs::read_to_string(target.join(META_FILENAME)).unwrap();
        assert!(meta.contains("specdev_version="));
        assert_eq!(
            read_manifest_version(&target).as_deref(),
            Some(CURRENT_VERSION)
        );
    }

    #[test]
    fn overwrites_on_reinstall() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");

        install_to(&target).unwrap();

        let skill = target.join("SKILL.md");
        let original = std::fs::read_to_string(&skill).unwrap();
        std::fs::write(&skill, "tampered").unwrap();

        install_to(&target).unwrap();

        let reinstalled = std::fs::read_to_string(&skill).unwrap();
        assert_eq!(original, reinstalled);
        assert_ne!(reinstalled, "tampered");
    }

    #[test]
    fn install_reports_installed_updated_unchanged() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");

        let report = install_to(&target).unwrap();
        assert_eq!(report.state, InstallState::Installed);
        assert_eq!(report.detail, CURRENT_VERSION);
        assert!(report.counts.is_empty());

        let report = install_to(&target).unwrap();
        assert_eq!(report.state, InstallState::Unchanged);
        assert!(report.counts.is_empty());

        // Older stamp, one file gone, one hand-edited: updated from 0.0.1.
        std::fs::write(target.join(META_FILENAME), "specdev_version=0.0.1\n")
            .unwrap();
        std::fs::remove_file(target.join("references/config.md")).unwrap();
        let skill = target.join("SKILL.md");
        let mut content = std::fs::read_to_string(&skill).unwrap();
        content.push_str("\nlocal edit\n");
        std::fs::write(&skill, content).unwrap();

        let report = install_to(&target).unwrap();
        assert_eq!(report.state, InstallState::Updated);
        assert_eq!(report.counts, "1 added, 1 changed");
        assert_eq!(report.detail, format!("0.0.1 → {CURRENT_VERSION}"));
    }

    #[test]
    fn reinstall_leaves_unchanged_files_alone() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");
        install_to(&target).unwrap();

        // A rewrite would fail; an untouched file keeps its mtime and mode.
        let skill = target.join("SKILL.md");
        let mut permissions = std::fs::metadata(&skill).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&skill, permissions).unwrap();

        let report = install_to(&target).unwrap();
        assert_eq!(report.state, InstallState::Unchanged);
    }

    #[test]
    fn skill_install_plain_rendering() {
        fn report(
            name: &'static str,
            state: InstallState,
            detail: &str,
            counts: &str,
        ) -> InstallReport {
            InstallReport {
                name,
                state,
                detail: detail.to_string(),
                counts: counts.to_string(),
            }
        }

        let scope = ScopeInstall {
            label: "Local",
            display: ".agents/skills".to_string(),
            skills: vec![
                report(
                    "specdev",
                    InstallState::Updated,
                    "0.5.1 → 0.5.2",
                    "3 added, 1 changed",
                ),
                report("decide", InstallState::Unchanged, "0.5.2", ""),
                report("code-health", InstallState::Unchanged, "0.5.2", ""),
                report("orchestrator", InstallState::Installed, "0.5.2", ""),
                report("crew", InstallState::Installed, "0.5.2", ""),
                report("workspace", InstallState::Installed, "0.5.2", ""),
            ],
        };

        let expected = concat!(
            "Local   .agents/skills\n",
            "  specdev      updated           0.5.1 → 0.5.2   3 added, 1 changed\n",
            "  decide       unchanged         0.5.2\n",
            "  code-health  unchanged         0.5.2\n",
            "  orchestrator installed         0.5.2\n",
            "  crew         installed         0.5.2\n",
            "  workspace    installed         0.5.2\n",
        );
        assert_eq!(render_install(&scope, &Palette { color: false }), expected);
    }

    #[test]
    fn skill_content_is_not_empty() {
        assert!(!SKILL_MD.is_empty());
        assert!(!EXAMPLES_MD.is_empty());
    }

    #[test]
    fn check_up_to_date_after_install() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");
        install_to(&target).unwrap();

        let report = check_at(&target, CURRENT_VERSION).unwrap();
        assert!(report.installed);
        for f in &report.files {
            assert_eq!(f.state, FileState::UpToDate, "{}: {:?}", f.path, f.state);
        }
    }

    #[test]
    fn check_stale() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");
        install_to(&target).unwrap();
        // simulate an older install: older content + older version stamp
        std::fs::write(target.join("SKILL.md"), "# old skill\n").unwrap();
        std::fs::write(target.join(META_FILENAME), "specdev_version=0.1.0\n")
            .unwrap();

        let report = check_at(&target, CURRENT_VERSION).unwrap();
        let skill = report.files.iter().find(|f| f.path == "SKILL.md").unwrap();
        assert_eq!(skill.state, FileState::Stale);
    }

    #[test]
    fn check_locally_modified() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");
        install_to(&target).unwrap();
        std::fs::write(target.join("SKILL.md"), "# tampered\n").unwrap();
        // manifest still carries CURRENT_VERSION

        let report = check_at(&target, CURRENT_VERSION).unwrap();
        let skill = report.files.iter().find(|f| f.path == "SKILL.md").unwrap();
        assert_eq!(skill.state, FileState::LocallyModified);
        // the untouched file is still up to date
        let ex = report
            .files
            .iter()
            .find(|f| f.path == "references/examples.md")
            .unwrap();
        assert_eq!(ex.state, FileState::UpToDate);
    }

    #[test]
    fn check_unknown_origin_without_manifest() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");
        install_to(&target).unwrap();
        std::fs::remove_file(target.join(META_FILENAME)).unwrap();
        std::fs::write(target.join("SKILL.md"), "# tampered\n").unwrap();

        let report = check_at(&target, CURRENT_VERSION).unwrap();
        let skill = report.files.iter().find(|f| f.path == "SKILL.md").unwrap();
        assert_eq!(skill.state, FileState::UnknownOrigin);
    }

    #[test]
    fn check_not_installed() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("skills/specdev");
        // nothing installed

        let report = check_at(&target, CURRENT_VERSION).unwrap();
        assert!(!report.installed);
        for f in &report.files {
            assert_eq!(f.state, FileState::Missing, "{}: {:?}", f.path, f.state);
        }
    }

    #[test]
    fn skill_check_plain_rendering() {
        fn file(path: &str, state: FileState) -> FileReport {
            FileReport {
                path: path.to_string(),
                state,
                installed_by: Some("0.5.1".to_string()),
            }
        }
        fn skill(
            name: &'static str,
            installed: bool,
            files: Vec<FileReport>,
        ) -> SkillCheck {
            SkillCheck {
                name,
                installed,
                files,
            }
        }

        let names = [
            "specdev",
            "decide",
            "code-health",
            "orchestrator",
            "crew",
            "workspace",
        ];
        let global = ScopeCheck {
            label: "Global",
            display: "~/.agents/skills".to_string(),
            skills: names
                .iter()
                .map(|name| skill(name, false, Vec::new()))
                .collect(),
        };
        let local = ScopeCheck {
            label: "Local",
            display: ".agents/skills".to_string(),
            skills: vec![
                skill(
                    "specdev",
                    true,
                    vec![
                        file("SKILL.md", FileState::UpToDate),
                        file("references/examples.md", FileState::Missing),
                        file("references/config.md", FileState::Missing),
                        file("references/cli.md", FileState::Missing),
                    ],
                ),
                skill("decide", true, vec![file("SKILL.md", FileState::UpToDate)]),
                skill(
                    "code-health",
                    true,
                    vec![file("SKILL.md", FileState::UpToDate)],
                ),
                skill("orchestrator", false, Vec::new()),
                skill("crew", false, Vec::new()),
                skill("workspace", false, Vec::new()),
            ],
        };

        let expected = concat!(
            "Global  ~/.agents/skills         not installed\n",
            "Local   .agents/skills\n",
            "  specdev      needs update      3 missing    run: specdev skill install --local\n",
            "      references/examples.md   missing\n",
            "      references/config.md     missing\n",
            "      references/cli.md        missing\n",
            "  decide       up to date        0.5.1\n",
            "  code-health  up to date        0.5.1\n",
            "  orchestrator not installed\n",
            "  crew         not installed\n",
            "  workspace    not installed\n",
        );
        assert_eq!(
            render_check(&[global, local], &Palette { color: false }),
            expected
        );
    }

    #[test]
    fn cmp_version_orders_correctly() {
        assert_eq!(cmp_version("0.1.0", "0.2.0"), Ordering::Less);
        assert_eq!(cmp_version("0.2.0", "0.2.0"), Ordering::Equal);
        assert_eq!(cmp_version("0.3.0", "0.2.0"), Ordering::Greater);
        assert_eq!(cmp_version("1.0.0", "0.99.99"), Ordering::Greater);
        assert_eq!(cmp_version("0.2", "0.2.0"), Ordering::Equal); // missing parts padded
        assert_eq!(cmp_version("0.10.0", "0.9.0"), Ordering::Greater); // numeric, not lexical
    }
}

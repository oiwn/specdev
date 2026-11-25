use std::cmp::Ordering;
use std::fs;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
/// (0020). `install`, `update`, `check`, and `local_drift` all iterate this
/// table and nothing else, so `update` never touches a skill specdev doesn't
/// bundle (vendor skills, copies under another name); a new skill drops in
/// here and everywhere picks it up.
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

/// One install scope: the global `~/.agents/skills` or the project's
/// `.agents/skills`.
struct Scope {
    label: &'static str,
    base: PathBuf,
    display: String,
}

impl Scope {
    fn new(local: bool) -> Self {
        if local {
            Scope::local()
        } else {
            Scope::global()
        }
    }

    fn global() -> Self {
        let base = home_dir().join(".agents/skills");
        Scope {
            label: "Global",
            display: display_path(&base),
            base,
        }
    }

    fn local() -> Self {
        Scope {
            label: "Local",
            base: PathBuf::from(".agents/skills"),
            display: ".agents/skills".to_string(),
        }
    }

    /// Both scopes, global first, as `check` and `update` report them.
    fn both() -> [Scope; 2] {
        [Scope::global(), Scope::local()]
    }

    /// Where one bundled skill installs in this scope.
    fn target(&self, skill: &BundledSkill) -> PathBuf {
        self.base.join(skill.name)
    }

    /// The project's own scope, the only one with a `.gitignore` to mind.
    fn is_local(&self) -> bool {
        self.label == "Local"
    }

    /// Installed once any bundled skill is in it — the line `check` draws
    /// between an expanded scope and "not installed". Other skills in the
    /// folder don't count: they are not specdev's to update.
    fn is_installed(&self) -> bool {
        SKILLS
            .iter()
            .any(|skill| self.target(skill).join("SKILL.md").exists())
    }
}

pub fn install(local: bool) -> Result<(), Error> {
    let scope = Scope::new(local);
    let report = with_gitignore_note(&scope, install_scope(&scope)?);
    print!("{}", render_install(&report, &Palette::detect()));
    Ok(())
}

/// `skill update`: bring every scope that already holds a bundled skill to
/// the bundled version, and leave the other scopes alone. All scopes are
/// brought up to date before anything is printed.
pub fn update() -> Result<(), Error> {
    let mut scopes = Vec::new();
    for scope in Scope::both() {
        scopes.push(match update_scope(&scope)? {
            Some(report) => {
                ScopeUpdate::Updated(with_gitignore_note(&scope, report))
            }
            None => ScopeUpdate::Skipped(scope),
        });
    }
    print!("{}", render_update(&scopes, &Palette::detect()));
    Ok(())
}

/// Install every bundled skill into one scope; nothing else.
fn install_scope(scope: &Scope) -> Result<ScopeInstall, Error> {
    let mut skills = Vec::new();
    for skill in SKILLS {
        skills.push(install_skill_to(&scope.target(skill), skill)?);
    }
    Ok(ScopeInstall {
        label: scope.label,
        display: scope.display.clone(),
        skills,
        note: None,
    })
}

/// The project's scope gets its `.gitignore` seen to after the install
/// (see `unignore_local_skills`). Only the commands go through here, so a
/// test on a temporary folder never reaches for a real `.agents/`.
fn with_gitignore_note(scope: &Scope, mut report: ScopeInstall) -> ScopeInstall {
    if scope.is_local() {
        report.note = unignore_local_skills(Path::new(""));
    }
    report
}

/// `skill update` in one scope: `None` when nothing is installed there, so
/// nothing is written.
fn update_scope(scope: &Scope) -> Result<Option<ScopeInstall>, Error> {
    if !scope.is_installed() {
        return Ok(None);
    }
    install_scope(scope).map(Some)
}

const IGNORE_FILE: &str = ".agents/.gitignore";
const IGNORE_BEGIN: &str = "# BEGIN specdev";
const IGNORE_END: &str = "# END specdev";

/// After a local install: a plugin manager (symposium) can leave a bare `*`
/// in `.agents/.gitignore`, which ignores everything specdev just installed.
/// Where that file is what ignores the skills, add specdev's exceptions to
/// it; the returned line says so in the report. `None` when there was
/// nothing to do: no such file, the skills aren't ignored, or git can't say.
/// Never a failure: the skills are installed, and this is a courtesy.
fn unignore_local_skills(root: &Path) -> Option<Note> {
    if !gitignore_ignores_skills(root).unwrap_or(false) {
        return None;
    }
    let path = root.join(IGNORE_FILE);
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(reason) => {
            return Some(Note::attention(format!(
                "{IGNORE_FILE} ignores the installed skills, but specdev can't read it: {reason}"
            )));
        }
    };
    let in_place = block_range(&existing).is_some();
    match with_ignore_block(&existing) {
        Some(text) => match fs::write(&path, text) {
            Ok(()) => Some(Note::done(format!(
                "{IGNORE_FILE} ignored the installed skills; exceptions {}",
                if in_place { "updated" } else { "added" }
            ))),
            Err(reason) => Some(Note::attention(format!(
                "{IGNORE_FILE}: can't add exceptions for the installed skills: {reason}"
            ))),
        },
        None => Some(Note::attention(format!(
            "{IGNORE_FILE}: its specdev block is current, but a later line still ignores the installed skills"
        ))),
    }
}

/// Whether `.agents/.gitignore` ignores a file specdev installs under
/// `.agents/skills/`, by asking git: `check-ignore` reads every ignore source
/// with the user's own rules and names the file and pattern that decided each
/// path, so a root `.gitignore` (which can't be undone from inside) and
/// other files don't count. `None` when git can't answer (no git, or no
/// repository here); nothing ignores the skills then either way.
fn gitignore_ignores_skills(root: &Path) -> Option<bool> {
    if !root.join(IGNORE_FILE).exists() {
        return None;
    }
    let mut paths = Vec::new();
    for skill in SKILLS {
        let dir = format!(".agents/skills/{}", skill.name);
        let files = skill
            .files
            .iter()
            .map(|(rel, _)| *rel)
            .chain([META_FILENAME]);
        for rel in files {
            paths.extend_from_slice(format!("{dir}/{rel}").as_bytes());
            paths.push(0);
        }
    }
    // The prefix is relative to the repository root: empty there, a path
    // ending in `/` below it; it ends with a newline either way.
    let prefix = git(root, &["rev-parse", "--show-prefix"], &[], &[0])?;
    let source = format!("{}.agents/.gitignore", prefix.trim_end());
    let report = git(
        root,
        &[
            "-c",
            "core.quotePath=false",
            "check-ignore",
            "--no-index",
            "-v",
            "-z",
            "--stdin",
        ],
        &paths,
        &[0, 1],
    )?;
    Some(gitignore_decides(&source, &report))
}

/// Whether `git check-ignore -v -z`'s report names `source` as the file
/// whose pattern decided a path. The fields come NUL-separated in fours:
/// source, line, pattern, path. A negation doesn't ignore.
fn gitignore_decides(source: &str, report: &str) -> bool {
    report
        .split('\0')
        .collect::<Vec<_>>()
        .chunks(4)
        .filter(|entry| entry.len() == 4)
        .any(|entry| entry[0] == source && !entry[2].starts_with('!'))
}

/// `git -C <root> <args>` with `input` on its stdin: stdout when the exit
/// status is one of `ok` (git answers "no" with 1 for `check-ignore`), `None`
/// when git can't run or refuses.
fn git(root: &Path, args: &[&str], input: &[u8], ok: &[i32]) -> Option<String> {
    let dir = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(input).ok()?;
    let output = child.wait_with_output().ok()?;
    let code = output.status.code()?;
    ok.contains(&code)
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The exceptions that make every bundled skill visible again, whatever the
/// file ignores: `skills/` first (git can't re-include a path whose parent
/// directory is excluded), then each skill's folder and everything in it
/// (after a bare `*`, files inside a re-included folder match `*` again).
/// No trailing newline; the caller writes the file's own.
fn ignore_block() -> String {
    let mut lines = vec![IGNORE_BEGIN.to_string(), "!/skills/".to_string()];
    for skill in SKILLS {
        lines.push(format!("!/skills/{}/", skill.name));
        lines.push(format!("!/skills/{}/**", skill.name));
    }
    lines.push(IGNORE_END.to_string());
    lines.join("\n")
}

/// `existing` with specdev's block of exceptions: where a block stands
/// already, else at the end. Every other byte stays as written, the file's
/// own line ending included. `None` when the block is there as it should be.
fn with_ignore_block(existing: &str) -> Option<String> {
    let eol = line_ending(existing);
    let block = ignore_block().replace('\n', eol);
    let mut out = String::with_capacity(existing.len() + block.len());
    match block_range(existing) {
        Some((start, end)) => {
            out.push_str(&existing[..start]);
            out.push_str(&block);
            out.push_str(&existing[end..]);
        }
        None => {
            out.push_str(existing);
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str(eol);
            }
            out.push_str(&block);
            out.push_str(eol);
        }
    }
    (out != existing).then_some(out)
}

/// Where the last complete block stands: from the start of its `BEGIN` line
/// to the end of its `END` line, line endings excluded.
fn block_range(text: &str) -> Option<(usize, usize)> {
    let mut found = None;
    let mut begin = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let marker = line.trim();
        if marker == IGNORE_BEGIN {
            begin = Some(at);
        } else if marker == IGNORE_END
            && let Some(start) = begin
        {
            begin = None;
            found = Some((start, at + line.trim_end().len()));
        }
        at += line.len();
    }
    found
}

/// The file's line ending: CRLF only when it uses nothing else.
fn line_ending(text: &str) -> &'static str {
    let newlines = text.matches('\n').count();
    if newlines > 0 && text.matches("\r\n").count() == newlines {
        "\r\n"
    } else {
        "\n"
    }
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
    let mut reports = Vec::new();
    for scope in Scope::both() {
        let mut skills = Vec::new();
        for skill in SKILLS {
            let report =
                check_skill_at(&scope.target(skill), CURRENT_VERSION, skill)?;
            skills.push(SkillCheck {
                name: skill.name,
                installed: report.installed,
                files: report.files,
            });
        }
        reports.push(ScopeCheck {
            label: scope.label,
            display: scope.display,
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

/// The global scope's path, with the home directory shown as `~`.
fn display_path(base: &Path) -> String {
    match base.strip_prefix(home_dir()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => base.display().to_string(),
    }
}

/// ANSI palette for `skill check`, `skill install`, and `skill update`: raw
/// escapes, only when stdout is a terminal and `NO_COLOR` is unset.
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
    /// Something done, or not done, outside the skills folder (`.gitignore`).
    note: Option<Note>,
}

/// One line under a scope's rows.
struct Note {
    text: String,
    tone: Tone,
}

impl Note {
    fn done(text: String) -> Self {
        Note {
            text,
            tone: Tone::Ok,
        }
    }

    /// Done what could be done, but the user may want to look.
    fn attention(text: String) -> Self {
        Note {
            text,
            tone: Tone::Action,
        }
    }
}

/// One scope as `skill update` reports it.
enum ScopeUpdate {
    /// Held a bundled skill: every bundled skill is at the bundled version.
    Updated(ScopeInstall),
    /// Held none: nothing was written.
    Skipped(Scope),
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
        if !scope_rows.iter().any(|row| row.installed) {
            out.push_str(&render_collapsed_scope(
                scope.label,
                &scope.display,
                label_width,
                path_width,
                "not installed",
                palette,
            ));
            continue;
        }

        let label = palette.bold(&format!("{:<label_width$}", scope.label));
        out.push_str(&label);
        out.push_str(&palette.bold(&scope.display));
        out.push('\n');

        // One update hint per scope, on its first skill that needs action.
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
                // One command covers every scope, so the hint names no flag.
                out.push_str(&palette.dim("run: specdev skill update"));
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

/// A scope with nothing to list per skill: its label and padded path on one
/// line, then a dim `note`.
fn render_collapsed_scope(
    label: &str,
    display: &str,
    label_width: usize,
    path_width: usize,
    note: &str,
    palette: &Palette,
) -> String {
    // The note never touches the path, whatever the measured columns.
    let path_width = path_width.max(display.chars().count() + 1);
    let mut out = palette.bold(&format!("{:<label_width$}", label));
    out.push_str(&palette.bold(&format!("{:<path_width$}", display)));
    out.push_str(&palette.dim(note));
    out.push('\n');
    out
}

/// Column widths of the scope blocks `skill install` and `skill update`
/// print, measured across every block they print so columns line up.
struct InstallLayout {
    label: usize,
    /// How far a collapsed scope line pads its path.
    path: usize,
    name: usize,
    state: usize,
    detail: usize,
}

impl InstallLayout {
    fn measure<'a>(skills: impl IntoIterator<Item = &'a InstallReport>) -> Self {
        let mut name = 0;
        let mut state = 0;
        let mut detail = 0;
        for skill in skills {
            name = name.max(skill.name.len());
            state = state.max(skill.state.label().len());
            detail = detail.max(skill.detail.chars().count());
        }
        let label = "Global".len().max("Local".len()) + 2;
        // The name and state columns match `skill check`, which lists every
        // bundled skill and sizes for "not installed", so the columns line up
        // with it — collapsed scope lines too when nothing is installed.
        let name = name.max(
            SKILLS
                .iter()
                .map(|skill| skill.name.len())
                .max()
                .unwrap_or(0),
        );
        let state = state.max("not installed".len()) + 5;
        InstallLayout {
            label,
            path: (2 + name + 1 + state).saturating_sub(label),
            name: name + 1,
            state,
            detail: detail + 3,
        }
    }
}

/// One scope with its skill rows: the header, then a row per skill.
fn render_scope(
    scope: &ScopeInstall,
    layout: &InstallLayout,
    palette: &Palette,
) -> String {
    let InstallLayout {
        label,
        name,
        state,
        detail,
        ..
    } = *layout;
    let mut out = String::new();
    out.push_str(&palette.bold(&format!("{:<label$}", scope.label)));
    out.push_str(&palette.bold(&scope.display));
    out.push('\n');
    for skill in &scope.skills {
        out.push_str(&format!("  {:<name$}", skill.name));
        out.push_str(
            &skill
                .state
                .tone()
                .paint(palette, &format!("{:<state$}", skill.state.label())),
        );
        if skill.counts.is_empty() {
            out.push_str(&skill.detail);
        } else {
            out.push_str(&format!("{:<detail$}", skill.detail));
            out.push_str(&skill.counts);
        }
        out.push('\n');
    }
    if let Some(note) = &scope.note {
        out.push_str("  ");
        out.push_str(&note.tone.paint(palette, &note.text));
        out.push('\n');
    }
    out
}

fn render_install(scope: &ScopeInstall, palette: &Palette) -> String {
    render_scope(scope, &InstallLayout::measure(&scope.skills), palette)
}

fn render_update(scopes: &[ScopeUpdate], palette: &Palette) -> String {
    let layout = InstallLayout::measure(
        scopes
            .iter()
            .filter_map(|scope| match scope {
                ScopeUpdate::Updated(scope) => Some(&scope.skills),
                ScopeUpdate::Skipped(_) => None,
            })
            .flatten(),
    );
    let mut out = String::new();
    for scope in scopes {
        match scope {
            ScopeUpdate::Updated(scope) => {
                out.push_str(&render_scope(scope, &layout, palette))
            }
            ScopeUpdate::Skipped(scope) => out.push_str(&render_collapsed_scope(
                scope.label,
                &scope.display,
                layout.label,
                layout.path,
                "not installed, skipped",
                palette,
            )),
        }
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
        let remedy = "run `specdev skill update`";
        for f in report
            .files
            .iter()
            .filter(|f| f.state != FileState::UpToDate)
        {
            let by = f.installed_by.as_deref().unwrap_or("?");
            let what = match f.state {
                FileState::Stale => format!(
                    "is stale (installed by specdev {by}, current is {CURRENT_VERSION}); {remedy}"
                ),
                FileState::LocallyModified => {
                    format!("differs from the bundled skill; {remedy} to overwrite")
                }
                FileState::NewerThanCurrent => format!(
                    "was installed by a newer specdev ({by}); reinstall the matching version after upgrading"
                ),
                FileState::UnknownOrigin => {
                    format!("has no version stamp; {remedy}")
                }
                FileState::Missing => {
                    format!("is missing from the local skill; {remedy}")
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
            diags[0].message.contains("specdev skill update"),
            "the remedy is update: {}",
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
        assert!(diags[0].message.contains("specdev skill update"));

        // Restored content: silent again; a missing file says so.
        std::fs::write(target.join("SKILL.md"), SKILL_MD).unwrap();
        assert!(local_drift(root).is_empty());
        std::fs::remove_file(target.join("references/config.md")).unwrap();
        let diags = local_drift(root);
        assert_eq!(diags.len(), 1);
        assert!(diags[0].message.contains("is missing"));
        assert!(diags[0].message.contains("specdev skill update"));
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

    /// An install report as `install_skill_to` would return it.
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

    /// A scope rooted at `base` (tests); only `update_scope` reads the disk.
    fn scope_at(base: &Path) -> Scope {
        Scope {
            label: "Local",
            base: base.to_path_buf(),
            display: ".agents/skills".to_string(),
        }
    }

    #[test]
    fn skill_install_plain_rendering() {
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
            note: None,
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

        // Something done outside the skills folder: one line under the rows.
        let scope = ScopeInstall {
            note: Some(Note::done("a note".into())),
            ..scope
        };
        let expected = format!("{expected}  a note\n");
        assert_eq!(render_install(&scope, &Palette { color: false }), expected);
    }

    #[test]
    fn skill_update_plain_rendering() {
        let updated = || ScopeInstall {
            label: "Global",
            display: "~/.agents/skills".to_string(),
            skills: vec![
                report(
                    "specdev",
                    InstallState::Updated,
                    "0.5.1 → 0.5.2",
                    "3 added, 1 changed",
                ),
                // Same version, edited by hand: no arrow, still a change.
                report("decide", InstallState::Updated, "0.5.2", "1 changed"),
                report("code-health", InstallState::Unchanged, "0.5.2", ""),
                report("orchestrator", InstallState::Installed, "0.5.2", ""),
                report("crew", InstallState::Unchanged, "0.5.2", ""),
                report("workspace", InstallState::Unchanged, "0.5.2", ""),
            ],
            note: None,
        };
        let global = concat!(
            "Global  ~/.agents/skills\n",
            "  specdev      updated           0.5.1 → 0.5.2   3 added, 1 changed\n",
            "  decide       updated           0.5.2           1 changed\n",
            "  code-health  unchanged         0.5.2\n",
            "  orchestrator installed         0.5.2\n",
            "  crew         unchanged         0.5.2\n",
            "  workspace    unchanged         0.5.2\n",
        );
        let skipped = |label: &'static str, display: &str| {
            ScopeUpdate::Skipped(Scope {
                label,
                base: PathBuf::new(),
                display: display.to_string(),
            })
        };
        let scopes = [
            ScopeUpdate::Updated(updated()),
            skipped("Local", ".agents/skills"),
        ];
        assert_eq!(
            render_update(&scopes, &Palette { color: false }),
            format!(
                "{global}Local   .agents/skills           not installed, skipped\n"
            )
        );

        // Two installed scopes share one set of columns: the short detail of
        // the second is padded to the first one's, so change counts line up.
        // The project's scope can carry a line about its `.gitignore`.
        let local = ScopeInstall {
            label: "Local",
            display: ".agents/skills".to_string(),
            skills: vec![
                report("specdev", InstallState::Updated, "0.5.2", "1 changed"),
                report("decide", InstallState::Unchanged, "0.5.2", ""),
            ],
            note: Some(Note::done(
                ".agents/.gitignore ignored the installed skills; exceptions added"
                    .into(),
            )),
        };
        let scopes = [ScopeUpdate::Updated(updated()), ScopeUpdate::Updated(local)];
        let expected = concat!(
            "Local   .agents/skills\n",
            "  specdev      updated           0.5.2           1 changed\n",
            "  decide       unchanged         0.5.2\n",
            "  .agents/.gitignore ignored the installed skills; exceptions added\n",
        );
        assert_eq!(
            render_update(&scopes, &Palette { color: false }),
            format!("{global}{expected}")
        );

        // Nothing installed anywhere: one line per scope, each `check`'s
        // collapsed line plus ", skipped", so the same columns in every build.
        let absent = |label: &'static str, display: &str| ScopeCheck {
            label,
            display: display.to_string(),
            skills: SKILLS
                .iter()
                .map(|skill| SkillCheck {
                    name: skill.name,
                    installed: false,
                    files: Vec::new(),
                })
                .collect(),
        };
        let expected = render_check(
            &[
                absent("Global", "~/.agents/skills"),
                absent("Local", ".agents/skills"),
            ],
            &Palette { color: false },
        )
        .replace("not installed\n", "not installed, skipped\n");
        assert!(
            expected.starts_with("Global  ~/.agents/skills")
                && expected.lines().count() == 2,
            "{expected}"
        );
        let scopes = [
            skipped("Global", "~/.agents/skills"),
            skipped("Local", ".agents/skills"),
        ];
        assert_eq!(render_update(&scopes, &Palette { color: false }), expected);
    }

    #[test]
    fn update_skips_a_missing_scope_and_updates_a_stale_one() {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().join("skills");
        let scope = scope_at(&base);
        let bundled = |name: &str| SKILLS.iter().find(|s| s.name == name).unwrap();

        // Nothing installed: skipped, and the scope isn't created.
        assert!(update_scope(&scope).unwrap().is_none());
        assert!(!base.exists());

        // A stale core skill (older content and stamp) next to a current one.
        let specdev = base.join("specdev");
        install_to(&specdev).unwrap();
        install_skill_to(&base.join("decide"), bundled("decide")).unwrap();
        std::fs::write(specdev.join("SKILL.md"), "# old skill\n").unwrap();
        std::fs::write(specdev.join(META_FILENAME), "specdev_version=0.0.1\n")
            .unwrap();

        let report = update_scope(&scope)
            .unwrap()
            .expect("an installed scope is updated");
        let (first, rest) = report.skills.split_first().unwrap();
        assert_eq!(first.name, "specdev");
        assert_eq!(first.state, InstallState::Updated);
        assert_eq!(first.detail, format!("0.0.1 → {CURRENT_VERSION}"));
        assert_eq!(first.counts, "1 changed");
        assert_eq!(
            std::fs::read_to_string(specdev.join("SKILL.md")).unwrap(),
            SKILL_MD
        );
        assert_eq!(
            read_manifest_version(&specdev).as_deref(),
            Some(CURRENT_VERSION)
        );
        assert_eq!(
            rest[0].state,
            InstallState::Unchanged,
            "{} was already current",
            rest[0].name
        );
        for skill in &rest[1..] {
            assert_eq!(skill.state, InstallState::Installed, "{}", skill.name);
        }

        // A second run reports nothing but unchanged skills.
        let report = update_scope(&scope).unwrap().unwrap();
        assert!(
            report
                .skills
                .iter()
                .all(|skill| skill.state == InstallState::Unchanged),
            "{:?}",
            report.skills
        );
    }

    #[test]
    fn update_leaves_skills_specdev_does_not_bundle_alone() {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().join("skills");
        let scope = scope_at(&base);
        let read = |rel: &str| std::fs::read_to_string(base.join(rel)).unwrap();

        // A vendor skill with a stale stamp, and a copy of a bundled skill
        // under another name, as a plugin sync leaves them.
        std::fs::create_dir_all(base.join("application-errors")).unwrap();
        std::fs::write(base.join("application-errors/SKILL.md"), "vendor skill\n")
            .unwrap();
        std::fs::write(
            base.join("application-errors/specdev.meta"),
            "specdev_version=0.0.1\n",
        )
        .unwrap();
        std::fs::create_dir_all(base.join("decide-d5d955b1")).unwrap();
        std::fs::write(base.join("decide-d5d955b1/SKILL.md"), "# copied\n")
            .unwrap();
        // A foreign file inside a bundled skill's folder.
        install_to(&base.join("specdev")).unwrap();
        std::fs::write(base.join("specdev/.symposium"), "").unwrap();

        let report = update_scope(&scope).unwrap().expect("specdev is installed");
        assert_eq!(report.skills[0].state, InstallState::Unchanged);

        assert_eq!(read("application-errors/SKILL.md"), "vendor skill\n");
        assert_eq!(
            read("application-errors/specdev.meta"),
            "specdev_version=0.0.1\n"
        );
        assert_eq!(read("decide-d5d955b1/SKILL.md"), "# copied\n");
        assert!(!base.join("decide-d5d955b1").join(META_FILENAME).exists());
        assert!(base.join("specdev/.symposium").exists());

        // Only the bundled skills are in a scope that holds nothing else:
        // a scope of copies alone isn't an install.
        let copies = tmp.path().join("copies");
        std::fs::create_dir_all(copies.join("decide-d5d955b1")).unwrap();
        std::fs::write(copies.join("decide-d5d955b1/SKILL.md"), "# copied\n")
            .unwrap();
        assert!(update_scope(&scope_at(&copies)).unwrap().is_none());
        assert_eq!(
            std::fs::read_dir(&copies).unwrap().count(),
            1,
            "nothing was installed next to the copy"
        );
    }

    #[test]
    fn ignore_block_is_added_after_a_bare_star() {
        let block = ignore_block();

        // The file a plugin sync leaves: a bare `*` and nothing else. The
        // user's bytes stay first, the block follows.
        assert_eq!(with_ignore_block("*\n").unwrap(), format!("*\n{block}\n"));
        // No trailing newline: one is added for them.
        assert_eq!(with_ignore_block("*").unwrap(), format!("*\n{block}\n"));
        assert_eq!(with_ignore_block("").unwrap(), format!("{block}\n"));
        assert_eq!(
            with_ignore_block("# plugin sync\n*\n!/.gitignore\n").unwrap(),
            format!("# plugin sync\n*\n!/.gitignore\n{block}\n")
        );

        // It re-includes every bundled skill, folders and contents, and
        // nothing else.
        let lines: Vec<&str> = block.lines().collect();
        assert_eq!(lines[1], "!/skills/");
        assert_eq!(
            (lines[0], *lines.last().unwrap()),
            (IGNORE_BEGIN, IGNORE_END)
        );
        for skill in SKILLS {
            assert!(lines.contains(&format!("!/skills/{}/", skill.name).as_str()));
            assert!(
                lines.contains(&format!("!/skills/{}/**", skill.name).as_str())
            );
        }
        assert_eq!(lines.len(), 3 + 2 * SKILLS.len());
    }

    #[test]
    fn ignore_block_is_added_after_a_slash_star() {
        // The exceptions other projects wrote by hand let the skills through
        // with `/*`; the block still fits after them.
        let hand_written = "/*\n!/.gitignore\n";
        assert_eq!(
            with_ignore_block(hand_written).unwrap(),
            format!("{hand_written}{}\n", ignore_block())
        );

        // A file with Windows line endings keeps them, in the block too.
        let crlf = "*\r\n!/.gitignore\r\n";
        assert_eq!(
            with_ignore_block(crlf).unwrap(),
            format!("{crlf}{}\r\n", ignore_block().replace('\n', "\r\n"))
        );
    }

    #[test]
    fn ignore_block_is_rewritten_in_place() {
        let before = "*\n!/.gitignore\n";
        let after = "# my note\n*.log\n";
        // An older block, short of the skill folders' contents.
        let old = "# BEGIN specdev\n!/skills/\n# END specdev\n";

        let rewritten =
            with_ignore_block(&format!("{before}{old}{after}")).unwrap();
        assert_eq!(rewritten, format!("{before}{}\n{after}", ignore_block()));

        // Current already: nothing to write, and the file stays as it is.
        assert_eq!(with_ignore_block(&rewritten), None);

        // Wherever the block stands, the lines around it keep their bytes:
        // an END line without its newline doesn't gain one.
        let at_end = format!("{before}# BEGIN specdev\n# END specdev");
        assert_eq!(
            with_ignore_block(&at_end).unwrap(),
            format!("{before}{}", ignore_block())
        );

        // A BEGIN without its END is someone's leftover, not the block: the
        // real one is appended after it.
        let dangling = format!("{before}# BEGIN specdev\n");
        assert_eq!(
            with_ignore_block(&dangling).unwrap(),
            format!("{dangling}{}\n", ignore_block())
        );
        assert_eq!(block_range(&dangling), None);
        assert_eq!(block_range("# END specdev\n"), None);
    }

    #[test]
    fn only_our_own_non_negated_patterns_count() {
        // What `git check-ignore -v -z --stdin` prints, seen from a project
        // inside a repository: fields in fours, one entry per matching
        // pattern, negations included.
        let entry = |source: &str, line: &str, pattern: &str, path: &str| {
            format!("{source}\0{line}\0{pattern}\0{path}\0")
        };
        let ours = "project/.agents/.gitignore";
        let ours_ignores = entry(ours, "1", "*", ".agents/skills/specdev/SKILL.md");
        let ours_reincludes = entry(
            ours,
            "7",
            "!/skills/decide/**",
            ".agents/skills/decide/SKILL.md",
        );
        let nested = entry(
            "project/.agents/skills/specdev/.gitignore",
            "1",
            "*",
            ".agents/skills/specdev/references/cli.md",
        );
        let root = entry(
            ".gitignore",
            "7",
            ".agents/",
            ".agents/skills/specdev/SKILL.md",
        );

        assert!(gitignore_decides(ours, &ours_ignores));
        // Only our negations match: the block does its job.
        assert!(!gitignore_decides(ours, &ours_reincludes));
        // Another file decides, a nested one or the root's: not ours to fix.
        assert!(!gitignore_decides(ours, &nested));
        assert!(!gitignore_decides(ours, &root));
        assert!(!gitignore_decides(ours, &format!("{nested}{root}")));
        // Any of ours, among others: the block is needed.
        assert!(gitignore_decides(
            ours,
            &format!("{nested}{ours_reincludes}{ours_ignores}")
        ));
        // No path matches any pattern: git prints nothing.
        assert!(!gitignore_decides(ours, ""));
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
            "  specdev      needs update      3 missing    run: specdev skill update\n",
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

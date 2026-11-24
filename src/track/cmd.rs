//! `specdev track ...` handlers. Each builds a report and emits it in the
//! requested format.

use std::fs;
use std::path::Path;

use chrono::{Local, NaiveDate};
use serde::Serialize;

use crate::Error;
use crate::config::Config;
use crate::md;
use crate::output::{self, Format, Report};
use crate::scan;
use crate::task::done::{CHANGELOG, insert_entry, is_dated_entry};
use crate::task::validate_slug;

use super::{TRACKS_DIR, Track};

/// How many checkpoints `track show` prints.
const SHOWN_CHECKPOINTS: usize = 3;

pub fn new(root: &Path, slug: &str, format: Format) -> Result<(), Error> {
    validate_slug(slug).map_err(Error::Usage)?;
    if !root.join("specs").is_dir() {
        return Err(Error::Usage(
            "No specs/ directory found. Run `specdev init` first.".to_string(),
        ));
    }
    let config = Config::load(root)?;
    let dir = root.join(TRACKS_DIR);
    let path = dir.join(format!("{slug}.md"));
    if path.exists() {
        return Err(Error::Usage(format!("{} already exists", path.display())));
    }
    fs::create_dir_all(&dir)?;
    crate::lock::write_atomic(&path, template(slug, &config.acceptance.default))?;
    output::emit(
        &NewReport {
            slug: slug.to_string(),
            path: path.display().to_string(),
        },
        format,
    )
}

fn template(slug: &str, acceptance: &[String]) -> String {
    let mut out = format!("# Track: {}\n", slug.replace('-', " "));
    for section in [
        "Goal",
        "State",
        "Decisions",
        "Units",
        "Acceptance",
        "Learned",
        "Checkpoints",
    ] {
        out.push_str(&format!("\n## {section}\n"));
        if section == "Acceptance" && !acceptance.is_empty() {
            out.push('\n');
            for item in acceptance {
                out.push_str(&format!("- [ ] `{item}`\n"));
            }
        }
    }
    out
}

pub fn list(root: &Path, format: Format) -> Result<(), Error> {
    let tracks = summaries(root)?;
    output::emit(&ListReport { tracks }, format)
}

/// One summary per open track; `status` shows the same lines.
pub fn summaries(root: &Path) -> Result<Vec<TrackSummary>, Error> {
    Ok(super::open(root)?.iter().map(TrackSummary::from).collect())
}

pub fn show(root: &Path, slug: &str, format: Format) -> Result<(), Error> {
    let track = super::find(root, slug)?;
    let mut units = track.units().into_iter();
    let current = units.next().map(|unit| CurrentUnit {
        name: unit.name,
        plan: Progress {
            done: unit.done,
            total: unit.total,
        },
    });
    let (done, total) = track.acceptance();
    let report = ShowReport {
        slug: track.slug.clone(),
        path: track.path.display().to_string(),
        title: track.title(),
        goal: track.goal(),
        current,
        later: units.map(|unit| unit.name).collect(),
        acceptance: Progress { done, total },
        open_remarks: scan::count_markers(&track.content).0,
        checkpoints: track
            .checkpoints()
            .into_iter()
            .take(SHOWN_CHECKPOINTS)
            .collect(),
        next: format!(
            "Work the current unit and tick its Plan; run the Acceptance; rewrite State and delete the finished unit; then `specdev track checkpoint {slug} \"<summary>\"` and stop for the operator's check."
        ),
    };
    output::emit(&report, format)
}

pub fn checkpoint(
    root: &Path,
    slug: &str,
    summary: &str,
    format: Format,
) -> Result<(), Error> {
    let summary = summary.trim();
    if summary.is_empty() || summary.contains('\n') {
        return Err(Error::Usage(
            "the checkpoint summary must be one non-empty line".to_string(),
        ));
    }
    let track = super::find(root, slug)?;
    let today = Local::now().date_naive();
    let line = format!("- {today} — {summary}");

    let changelog_path = root.join(CHANGELOG);
    let changelog = if changelog_path.exists() {
        fs::read_to_string(&changelog_path)?
    } else {
        "# Changelog\n".to_string()
    };
    let changelog = changelog_with(&changelog, today, &track, summary);

    crate::lock::write_atomic(&track.path, track.with_checkpoint(&line))?;
    crate::lock::write_atomic(&changelog_path, changelog)?;
    output::emit(
        &CheckpointReport {
            slug: track.slug.clone(),
            path: track.path.display().to_string(),
            line: line.trim_start_matches("- ").to_string(),
            changelog: changelog_path.display().to_string(),
        },
        format,
    )
}

/// The changelog with this checkpoint: a bullet in the track's entry when
/// that entry is the newest one and from today, else a new entry on top.
fn changelog_with(
    existing: &str,
    date: NaiveDate,
    track: &Track,
    summary: &str,
) -> String {
    let heading = format!("{date} — {}", track.title());
    let marker = format!("- Track `{}`", track.slug);
    let outline = md::outline(existing);
    let newest = outline
        .headings
        .iter()
        .position(|h| h.level == 2 && is_dated_entry(h));
    if let Some(index) = newest
        && outline.headings[index].text == heading
    {
        let start = outline.headings[index].line;
        let end = outline.headings[index + 1..]
            .iter()
            .find(|h| h.level <= 2)
            .map_or(outline.lines, |h| h.line - 1);
        let marker_line = existing
            .lines()
            .enumerate()
            .map(|(i, line)| (i + 1, line))
            .find(|(n, line)| (start..=end).contains(n) && line.trim() == marker)
            .map(|(n, _)| n);
        if let Some(n) = marker_line {
            let at: usize = existing
                .split_inclusive('\n')
                .take(n - 1)
                .map(str::len)
                .sum();
            return format!("{}- {summary}\n{}", &existing[..at], &existing[at..]);
        }
    }
    insert_entry(
        existing,
        &format!("## {heading}\n\n- {summary}\n{marker}\n"),
    )
}

#[derive(Serialize)]
struct NewReport {
    slug: String,
    path: String,
}

impl Report for NewReport {
    fn text(&self) -> String {
        format!("Created {}", self.path)
    }
}

#[derive(Serialize)]
pub struct TrackSummary {
    pub slug: String,
    pub title: String,
    /// The first unit under `## Units`.
    pub current: Option<String>,
    pub units: usize,
    pub last_checkpoint: Option<String>,
}

impl From<&Track> for TrackSummary {
    fn from(track: &Track) -> Self {
        let units = track.units();
        Self {
            slug: track.slug.clone(),
            title: track.title(),
            current: units.first().map(|unit| unit.name.clone()),
            units: units.len(),
            last_checkpoint: track.checkpoints().into_iter().next(),
        }
    }
}

impl TrackSummary {
    /// `slug — current: <unit> (N units)`, or what is missing.
    pub fn line(&self) -> String {
        match &self.current {
            Some(current) => format!(
                "{} — current: {current} ({} left)",
                self.slug,
                plural(self.units, "unit")
            ),
            None => format!("{} — no units", self.slug),
        }
    }
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

#[derive(Serialize)]
struct ListReport {
    tracks: Vec<TrackSummary>,
}

impl Report for ListReport {
    fn text(&self) -> String {
        if self.tracks.is_empty() {
            return "No tracks.".to_string();
        }
        let mut out = Vec::new();
        for track in &self.tracks {
            out.push(track.line());
            if let Some(checkpoint) = &track.last_checkpoint {
                out.push(format!("  last checkpoint: {checkpoint}"));
            }
        }
        out.join("\n")
    }
}

#[derive(Serialize)]
struct Progress {
    done: usize,
    total: usize,
}

#[derive(Serialize)]
struct CurrentUnit {
    name: String,
    plan: Progress,
}

#[derive(Serialize)]
struct ShowReport {
    slug: String,
    path: String,
    title: String,
    goal: Option<String>,
    current: Option<CurrentUnit>,
    /// Units after the current one, in work order.
    later: Vec<String>,
    acceptance: Progress,
    open_remarks: usize,
    /// Newest first.
    checkpoints: Vec<String>,
    next: String,
}

impl Report for ShowReport {
    fn text(&self) -> String {
        let mut lines = vec![
            format!("{} — {}", self.slug, self.title),
            format!("File:        {}", self.path),
        ];
        if let Some(goal) = &self.goal {
            lines.push(format!("Goal:        {goal}"));
        }
        match &self.current {
            Some(unit) => lines.push(format!(
                "Current:     {} ({}/{} steps done)",
                unit.name, unit.plan.done, unit.plan.total
            )),
            None => lines.push("Current:     (no units)".to_string()),
        }
        if !self.later.is_empty() {
            lines.push(format!("Later:       {}", self.later.join("; ")));
        }
        lines.push(format!(
            "Acceptance:  {}/{} ticked",
            self.acceptance.done, self.acceptance.total
        ));
        if self.open_remarks > 0 {
            lines.push(format!("Remarks:     {} open ^^^", self.open_remarks));
        }
        if !self.checkpoints.is_empty() {
            lines.push("Checkpoints:".to_string());
            lines.extend(self.checkpoints.iter().map(|c| format!("  - {c}")));
        }
        lines.push(format!("Next:        {}", self.next));
        lines.join("\n")
    }
}

#[derive(Serialize)]
struct CheckpointReport {
    slug: String,
    path: String,
    line: String,
    changelog: String,
}

impl Report for CheckpointReport {
    fn text(&self) -> String {
        format!(
            "Checkpoint in {}: {}\nUpdated {}",
            self.path, self.line, self.changelog
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        Track::parse(
            "specs/tracks/svc.md".into(),
            "# Track: the service\n\n## Checkpoints\n".to_string(),
        )
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, day).unwrap()
    }

    #[test]
    fn template_has_every_section_and_default_acceptance() {
        let out = template("my-track", &["cargo test".to_string()]);
        assert!(out.starts_with("# Track: my track\n\n## Goal\n"), "{out}");
        assert!(
            out.contains("## Acceptance\n\n- [ ] `cargo test`\n"),
            "{out}"
        );
        assert!(out.ends_with("## Checkpoints\n"), "{out}");
        assert_eq!(crate::fmt::normalize(&out), out, "template is formatted");
    }

    #[test]
    fn first_checkpoint_of_a_day_is_a_new_changelog_entry() {
        let existing = "# Changelog\n\n## 2026-11-10 — older\n\n- x\n";
        let out = changelog_with(existing, date(11), &track(), "unit one");
        assert_eq!(
            out,
            "# Changelog\n\n## 2026-11-11 — the service\n\n- unit one\n- Track `svc`\n\n## 2026-11-10 — older\n\n- x\n"
        );
    }

    #[test]
    fn later_checkpoints_that_day_join_the_newest_entry() {
        let existing = "# Changelog\n\n## 2026-11-11 — the service\n\n- unit one\n- Track `svc`\n\n## 2026-11-10 — older\n\n- x\n";
        let out = changelog_with(existing, date(11), &track(), "unit two");
        assert_eq!(
            out,
            "# Changelog\n\n## 2026-11-11 — the service\n\n- unit one\n- unit two\n- Track `svc`\n\n## 2026-11-10 — older\n\n- x\n"
        );
        // Not the newest entry any more: a new one goes on top.
        let buried = format!(
            "# Changelog\n\n## 2026-11-11 — a task\n\n- t\n\n{}",
            existing.strip_prefix("# Changelog\n\n").unwrap()
        );
        let out = changelog_with(&buried, date(11), &track(), "unit three");
        assert!(
            out.starts_with(
                "# Changelog\n\n## 2026-11-11 — the service\n\n- unit three\n- Track `svc`\n\n## 2026-11-11 — a task\n"
            ),
            "{out}"
        );
    }
}

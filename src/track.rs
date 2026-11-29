//! Tracks: continuous tasks kept as plain Markdown in `specs/tracks/`.
//!
//! A track has no frontmatter and no log. It is open while its file sits in
//! `specs/tracks/`; the operator closes one by moving or deleting it. The
//! agent edits the file; the only command that writes it is `track
//! checkpoint`, which adds one line to `## Checkpoints` and keeps every
//! other byte.

pub mod cmd;

use std::fs;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use crate::Error;
use crate::diag::Diagnostic;
use crate::md;

pub const TRACKS_DIR: &str = "specs/tracks";

/// Slugs are lowercase ASCII words joined by single dashes.
pub(crate) fn validate_slug(slug: &str) -> Result<(), String> {
    let valid = !slug.is_empty()
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && !slug.contains("--");
    if valid {
        Ok(())
    } else {
        Err(format!(
            "invalid slug `{slug}`: use lowercase letters, digits, and single dashes"
        ))
    }
}

pub const UNITS: &str = "Units";
pub const CHECKPOINTS: &str = "Checkpoints";
const GOAL: &str = "Goal";
const ACCEPTANCE: &str = "Acceptance";

/// Sections `check` expects in every track.
const REQUIRED_SECTIONS: [&str; 3] = [GOAL, UNITS, CHECKPOINTS];

const TITLE_PREFIX: &str = "Track:";

pub struct Track {
    pub slug: String,
    pub path: PathBuf,
    pub content: String,
    outline: md::Outline,
}

/// One `###` section under `## Units`.
#[derive(Debug, PartialEq, Eq)]
pub struct Unit {
    pub name: String,
    /// Ticked and total checkboxes in the unit.
    pub done: usize,
    pub total: usize,
}

impl Track {
    pub fn parse(path: PathBuf, content: String) -> Self {
        let slug = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let outline = md::outline(&content);
        Self {
            slug,
            path,
            content,
            outline,
        }
    }

    /// The `# Track: <title>` heading without its prefix; the slug when the
    /// file has no heading.
    pub fn title(&self) -> String {
        match self.outline.first_heading() {
            Some(text) => text
                .strip_prefix(TITLE_PREFIX)
                .unwrap_or(text)
                .trim()
                .to_string(),
            None => self.slug.clone(),
        }
    }

    /// Units in file order; the first is the current one.
    pub fn units(&self) -> Vec<Unit> {
        let Some(section) = self.outline.section(UNITS) else {
            return Vec::new();
        };
        let headings = &self.outline.headings;
        headings
            .iter()
            .enumerate()
            .filter(|(_, h)| h.level == 3 && section.contains(&h.line))
            .map(|(i, h)| {
                let end = headings[i + 1..]
                    .iter()
                    .find(|next| next.level <= 3)
                    .map_or(*section.end(), |next| next.line - 1);
                let (done, total) = self.checkboxes_in(h.line..=end);
                Unit {
                    name: h.text.clone(),
                    done,
                    total,
                }
            })
            .collect()
    }

    fn checkboxes_in(&self, lines: RangeInclusive<usize>) -> (usize, usize) {
        let boxes = self
            .outline
            .checkboxes
            .iter()
            .filter(|c| lines.contains(&c.line));
        let (mut done, mut total) = (0, 0);
        for checkbox in boxes {
            total += 1;
            done += usize::from(checkbox.checked);
        }
        (done, total)
    }

    /// Ticked and total boxes of the shared `## Acceptance`.
    pub fn acceptance(&self) -> (usize, usize) {
        self.outline.checkbox_counts_in(ACCEPTANCE)
    }

    /// First prose line of `## Goal`.
    pub fn goal(&self) -> Option<String> {
        self.section_lines(GOAL)
            .map(|(_, line)| line.trim())
            .find(|line| !line.is_empty())
            .map(str::to_string)
    }

    /// Checkpoint lines without their bullet, in file order (newest first).
    pub fn checkpoints(&self) -> Vec<String> {
        self.section_lines(CHECKPOINTS)
            .filter_map(|(_, line)| line.trim().strip_prefix("- "))
            .map(|line| line.trim().to_string())
            .collect()
    }

    /// `(1-based line, text)` of a `##` section's body, code blocks skipped.
    fn section_lines(&self, name: &str) -> impl Iterator<Item = (usize, &str)> {
        let range = self.outline.section(name);
        self.content
            .lines()
            .enumerate()
            .map(|(i, line)| (i + 1, line))
            .filter(move |(n, _)| {
                range.as_ref().is_some_and(|r| r.contains(n))
                    && !self.outline.is_in_code(*n)
            })
    }

    /// The file with `line` added at the top of `## Checkpoints`; the
    /// section is appended when the file has none. Every other byte stays.
    pub fn with_checkpoint(&self, line: &str) -> String {
        let content = &self.content;
        let Some(section) = self.outline.section(CHECKPOINTS) else {
            let mut out = content.clone();
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
            out.push_str(&format!("## {CHECKPOINTS}\n\n{line}\n"));
            return out;
        };
        let offset = |before: usize| -> usize {
            content
                .split_inclusive('\n')
                .take(before - 1)
                .map(str::len)
                .sum()
        };
        let first = self
            .section_lines(CHECKPOINTS)
            .find(|(_, text)| !text.trim().is_empty())
            .map(|(n, _)| n);
        match first {
            // Above the newest entry (or whatever the section starts with).
            Some(n) => {
                let at = offset(n);
                format!("{}{line}\n{}", &content[..at], &content[at..])
            }
            // An empty section: one blank line under the heading, then the
            // entry.
            None => {
                let at = offset(*section.start());
                let mut out = content[..at].to_string();
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&format!("\n{line}\n"));
                out.push_str(&content[at..]);
                out
            }
        }
    }
}

/// Open track files: `specs/tracks/*.md`, sorted; nothing from subfolders.
pub fn files(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let dir = root.join(TRACKS_DIR);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path.extension().is_some_and(|e| e == "md")
                && !path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('_'))
        })
        .collect();
    files.sort();
    Ok(files)
}

/// Every open track, in file-name order.
pub fn open(root: &Path) -> Result<Vec<Track>, Error> {
    files(root)?
        .into_iter()
        .map(|path| {
            let content = fs::read_to_string(&path)?;
            Ok(Track::parse(path, content))
        })
        .collect()
}

/// The open track named `slug`.
pub fn find(root: &Path, slug: &str) -> Result<Track, Error> {
    let tracks = open(root)?;
    let known: Vec<String> = tracks.iter().map(|t| t.slug.clone()).collect();
    tracks
        .into_iter()
        .find(|track| track.slug == slug)
        .ok_or_else(|| {
            let hint = if known.is_empty() {
                "there are no open tracks".to_string()
            } else {
                format!("open tracks: {}", known.join(", "))
            };
            Error::Usage(format!("no track `{slug}` in {TRACKS_DIR}/; {hint}"))
        })
}

/// `check` warnings for the track contract. Size, tables, and formatting
/// come from `quality` and `fmt`.
pub fn diagnostics(root: &Path) -> Result<Vec<Diagnostic>, Error> {
    let mut diags = Vec::new();
    for track in open(root)? {
        for section in REQUIRED_SECTIONS {
            if track.outline.section(section).is_none() {
                diags.push(Diagnostic::warning(
                    &track.path,
                    None,
                    "track-section",
                    format!("missing `## {section}` section"),
                ));
            }
        }
    }
    Ok(diags)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# Track: sample work

## Goal

Ship the sample.

## Units

### first unit

Goal: do the first thing.

- [x] one
- [ ] two

### second unit

- [ ] three

## Acceptance

- [x] `cargo test`
- [ ] `cargo clippy`

## Checkpoints

- 2026-11-10 — opened
";

    fn track(content: &str) -> Track {
        Track::parse("specs/tracks/sample.md".into(), content.to_string())
    }

    #[test]
    fn slug_rules() {
        assert!(validate_slug("release-0-5-2").is_ok());
        for bad in ["", "-a", "a-", "a--b", "A", "a_b", "a b"] {
            assert!(validate_slug(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn reads_title_goal_units_and_progress() {
        let t = track(SAMPLE);
        assert_eq!(t.slug, "sample");
        assert_eq!(t.title(), "sample work");
        assert_eq!(t.goal().as_deref(), Some("Ship the sample."));
        assert_eq!(
            t.units(),
            vec![
                Unit {
                    name: "first unit".into(),
                    done: 1,
                    total: 2
                },
                Unit {
                    name: "second unit".into(),
                    done: 0,
                    total: 1
                },
            ]
        );
        assert_eq!(t.acceptance(), (1, 2));
        assert_eq!(t.checkpoints(), vec!["2026-11-10 — opened"]);
    }

    #[test]
    fn headings_in_code_blocks_are_not_units() {
        let t = track("# Track: x\n\n## Units\n\n```\n### not a unit\n```\n");
        assert!(t.units().is_empty());
        assert_eq!(track("no heading\n").title(), "sample");
    }

    #[test]
    fn checkpoint_goes_above_the_newest_and_keeps_the_rest() {
        let t = track(SAMPLE);
        let out = t.with_checkpoint("- 2026-11-11 — first unit landed");
        assert_eq!(
            out,
            SAMPLE.replace(
                "- 2026-11-10 — opened\n",
                "- 2026-11-11 — first unit landed\n- 2026-11-10 — opened\n"
            )
        );
    }

    #[test]
    fn checkpoint_fills_an_empty_section_or_adds_one() {
        let empty = track("# Track: x\n\n## Checkpoints\n\n## Learned\n\n- a\n");
        assert_eq!(
            empty.with_checkpoint("- new"),
            "# Track: x\n\n## Checkpoints\n\n- new\n\n## Learned\n\n- a\n"
        );
        let at_end = track("# Track: x\n\n## Checkpoints");
        assert_eq!(
            at_end.with_checkpoint("- new"),
            "# Track: x\n\n## Checkpoints\n\n- new\n"
        );
        let missing = track("# Track: x\n\n## Goal\n\nG.");
        assert_eq!(
            missing.with_checkpoint("- new"),
            "# Track: x\n\n## Goal\n\nG.\n\n## Checkpoints\n\n- new\n"
        );
    }
}

//! Shared CHANGELOG entry formatting and insertion for stored tasks and tracks.

use chrono::NaiveDate;

use crate::md;

pub const CHANGELOG: &str = "CHANGELOG.md";

/// Format one shipped-task entry.
pub fn changelog_entry(
    date: NaiveDate,
    title: &str,
    summary: &str,
    id: &str,
    source: Option<&str>,
) -> String {
    let source = source
        .map(|source| format!("; source: {source}"))
        .unwrap_or_default();
    format!("## {date} — {title}\n\n- {summary}\n- Task `{id}`{source}\n")
}

/// Whether the changelog already has this task's entry (a retried close).
pub fn has_entry(changelog: &str, id: &str) -> bool {
    changelog.contains(&format!("- Task `{id}`"))
}

/// A `## 2026-10-05 — title` entry heading; a `[2026-10-05]` bracket prefix
/// (keep-a-changelog style) is tolerated.
pub(crate) fn is_dated_entry(heading: &md::Heading) -> bool {
    let text = heading.text.trim_start_matches('[');
    text.len() >= 10 && NaiveDate::parse_from_str(&text[..10], "%Y-%m-%d").is_ok()
}

/// Insert `entry` above the newest dated entry (`## YYYY-MM-DD …` — the
/// dated region is newest-first), keeping every other byte. Changelogs with
/// no dated entries get the entry above their first level-2 heading of any
/// kind; one with no level-2 headings at all gets it appended.
pub(crate) fn insert_entry(existing: &str, entry: &str) -> String {
    let outline = md::outline(existing);
    let target = outline
        .headings
        .iter()
        .find(|h| h.level == 2 && is_dated_entry(h))
        .or_else(|| outline.headings.iter().find(|h| h.level == 2));
    match target {
        Some(h) => {
            let at: usize = existing
                .split_inclusive('\n')
                .take(h.line - 1)
                .map(str::len)
                .sum();
            format!("{}{entry}\n{}", &existing[..at], &existing[at..])
        }
        None => {
            let mut out = existing.to_string();
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
            out.push_str(entry);
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATE: &str = "\
# Changelog

Intro.

<!-- Entry template:
## YYYY-MM-DD — <task title>

- what shipped
-->
";

    #[test]
    fn entry_format_and_retry_detection() {
        let date = NaiveDate::from_ymd_opt(2026, 10, 5).unwrap();
        let entry = changelog_entry(
            date,
            "warn on stale ctx",
            "Warns.",
            "k7f3",
            Some("gh-12"),
        );
        assert_eq!(
            entry,
            "## 2026-10-05 — warn on stale ctx\n\n- Warns.\n- Task `k7f3`; source: gh-12\n"
        );
        assert!(has_entry(&entry, "k7f3"));
        assert!(!has_entry(&entry, "k7f4"));
        assert!(
            changelog_entry(date, "t", "s", "k7f3", None).ends_with("`k7f3`\n")
        );
    }

    #[test]
    fn inserts_above_the_newest_entry() {
        let old = format!("{TEMPLATE}\n## 2026-10-03 — older\n\n- shipped\n");
        let out = insert_entry(&old, "## NEW\n\n- x\n");
        assert_eq!(
            out,
            format!(
                "{TEMPLATE}\n## NEW\n\n- x\n\n## 2026-10-03 — older\n\n- shipped\n"
            )
        );
    }

    #[test]
    fn appends_when_there_are_no_entries() {
        let out = insert_entry(TEMPLATE, "## NEW\n\n- x\n");
        assert_eq!(out, format!("{TEMPLATE}\n## NEW\n\n- x\n"));
        assert_eq!(
            insert_entry("# Changelog\n", "## NEW\n"),
            "# Changelog\n\n## NEW\n"
        );
        assert_eq!(insert_entry("", "## NEW\n"), "## NEW\n");
    }

    #[test]
    fn headings_in_code_blocks_are_not_entries() {
        let old = "# Changelog\n\n```\n## not an entry\n```\n\n## real\n";
        let out = insert_entry(old, "## NEW\n");
        assert_eq!(
            out,
            "# Changelog\n\n```\n## not an entry\n```\n\n## NEW\n\n## real\n"
        );
    }

    #[test]
    fn dated_entries_win_over_earlier_undated_headings() {
        let old = "# Changelog\n\n## [Unreleased]\n\n- pending\n\n## Notes\n\nlong\nprose\n\n## 2026-10-01 — shipped\n\n- x\n";
        let out = insert_entry(old, "## NEW\n");
        assert_eq!(
            out,
            "# Changelog\n\n## [Unreleased]\n\n- pending\n\n## Notes\n\nlong\nprose\n\n## NEW\n\n## 2026-10-01 — shipped\n\n- x\n"
        );
    }

    #[test]
    fn bracketed_dates_count_as_entries() {
        let old = "# Changelog\n\n## [Unreleased]\n\n- pending\n\n## [2026-10-01] — shipped\n\n- x\n";
        let out = insert_entry(old, "## NEW\n");
        assert_eq!(
            out,
            "# Changelog\n\n## [Unreleased]\n\n- pending\n\n## NEW\n\n## [2026-10-01] — shipped\n\n- x\n"
        );
    }

    #[test]
    fn undated_only_changelog_keeps_the_first_heading_rule() {
        let old = "# Changelog\n\nlong\nintro.\n\n## [Unreleased]\n\n- pending\n";
        let out = insert_entry(old, "## NEW\n");
        assert_eq!(
            out,
            "# Changelog\n\nlong\nintro.\n\n## NEW\n\n## [Unreleased]\n\n- pending\n"
        );
    }
}

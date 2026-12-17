//! A per-project statistics snapshot for the TUI's Statistics popup: specs,
//! open tracks, stored tasks, and recent activity. Collection only reads;
//! the model decides when to collect and how to show the result.

use std::path::Path;

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use specdev_api::task::{Priority, Status, Task};

use crate::Error;

use super::theme::Theme;

/// Milliseconds in a day, for the activity windows.
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const WEEK_MS: i64 = 7 * DAY_MS;
const MONTH_MS: i64 = 30 * DAY_MS;
/// How many recently updated tasks Activity lists.
const NEWEST: usize = 5;
/// Width of the label column in the plain aligned rows.
const LABEL: usize = 12;

const STATUSES: [Status; 7] = [
    Status::Draft,
    Status::Ready,
    Status::InProgress,
    Status::Approval,
    Status::Blocked,
    Status::Done,
    Status::Dropped,
];

const PRIORITIES: [Priority; 4] =
    [Priority::P0, Priority::P1, Priority::P2, Priority::P3];

/// Everything the Statistics popup shows about one project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ProjectStats {
    pub(crate) specs: SpecsStats,
    pub(crate) tracks: Vec<TrackStat>,
    /// `None` when the TUI has no task list (the store is offline).
    pub(crate) tasks: Option<TasksStats>,
    /// `None` when the TUI has no task list (the store is offline).
    pub(crate) activity: Option<Activity>,
    /// Whether the task list is a stale cache: the numbers still count, and
    /// the Tasks heading says so.
    pub(crate) tasks_cached: bool,
}

impl ProjectStats {
    /// Collect the project at `root`. `tasks` is the cached task list, or
    /// `None` when the store is not available; `now_ms` is the clock used for
    /// the activity windows and relative ages.
    pub(crate) fn collect(
        root: &Path,
        tasks: Option<&[Task]>,
        now_ms: i64,
    ) -> Result<Self, Error> {
        let tracks = crate::track::cmd::summaries(root)?
            .into_iter()
            .map(|track| TrackStat {
                slug: track.slug,
                units: track.units,
            })
            .collect();
        let (task_stats, activity) = match tasks {
            Some(tasks) => (
                Some(TasksStats::collect(tasks)),
                Some(Activity::collect(tasks, now_ms)),
            ),
            None => (None, None),
        };
        Ok(Self {
            specs: specs(root)?,
            tracks,
            tasks: task_stats,
            activity,
            tasks_cached: false,
        })
    }

    /// The popup's plain text: four sections, labels muted, task statuses in
    /// the files pane's colors.
    pub(crate) fn lines(&self, theme: &Theme) -> Vec<Line<'static>> {
        let mut lines = Vec::new();

        section(&mut lines, "Specs", theme);
        stat(&mut lines, "files", self.specs.files, theme.muted);
        stat(&mut lines, "lines", self.specs.lines, theme.muted);
        stat(&mut lines, "words", self.specs.words, theme.muted);
        stat(
            &mut lines,
            "checkboxes",
            format!("{} done, {} open", self.specs.checked, self.specs.unchecked),
            theme.muted,
        );
        stat(
            &mut lines,
            "remarks",
            format!("{} open", self.specs.open_remarks),
            theme.muted,
        );

        section(&mut lines, "Tracks", theme);
        stat(&mut lines, "open", self.tracks.len(), theme.muted);
        for track in &self.tracks {
            stat(
                &mut lines,
                &track.slug,
                units_left(track.units),
                theme.muted,
            );
        }

        if self.tasks_cached {
            lines.push(Line::from(vec![
                Span::styled("Tasks", theme.heading),
                Span::styled("  (cached)", theme.muted),
            ]));
        } else {
            section(&mut lines, "Tasks", theme);
        }
        match &self.tasks {
            None => offline(&mut lines, theme),
            Some(tasks) => {
                stat(&mut lines, "total", tasks.total, theme.muted);
                for (status, count) in STATUSES.iter().zip(tasks.by_status) {
                    stat(
                        &mut lines,
                        status.as_str(),
                        count,
                        status_style(theme, *status),
                    );
                }
                for (priority, count) in PRIORITIES.iter().zip(tasks.by_priority) {
                    stat(&mut lines, priority.as_str(), count, theme.muted);
                }
                stat(&mut lines, "open P0", tasks.open_p0, theme.muted);
                stat(&mut lines, "open P1", tasks.open_p1, theme.muted);
            }
        }

        section(&mut lines, "Activity", theme);
        match &self.activity {
            None => offline(&mut lines, theme),
            Some(activity) => {
                stat(
                    &mut lines,
                    "created",
                    format!(
                        "{} in 7d, {} in 30d",
                        activity.created_7d, activity.created_30d
                    ),
                    theme.muted,
                );
                stat(
                    &mut lines,
                    "updated",
                    format!(
                        "{} in 7d, {} in 30d",
                        activity.updated_7d, activity.updated_30d
                    ),
                    theme.muted,
                );
                lines.push(Line::styled("  newest", theme.muted));
                for recent in &activity.newest {
                    lines.push(Line::from(vec![
                        Span::styled(format!("  {:<6}", recent.id), theme.muted),
                        Span::raw(recent.name.clone()),
                        Span::raw("  "),
                        Span::styled(
                            recent.status.as_str(),
                            status_style(theme, recent.status),
                        ),
                        Span::raw("  "),
                        Span::styled(recent.age.clone(), theme.muted),
                    ]));
                }
            }
        }

        lines
    }
}

/// Spec totals across every Markdown file under `specs/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SpecsStats {
    pub(crate) files: usize,
    pub(crate) lines: usize,
    pub(crate) words: usize,
    pub(crate) open_remarks: usize,
    pub(crate) checked: usize,
    pub(crate) unchecked: usize,
}

/// One open track and the units left in its current State section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackStat {
    pub(crate) slug: String,
    pub(crate) units: usize,
}

/// Task totals, with status and priority counts in their section order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TasksStats {
    pub(crate) total: usize,
    pub(crate) by_status: [usize; STATUSES.len()],
    pub(crate) by_priority: [usize; PRIORITIES.len()],
    /// Open (not done or dropped) tasks at each priority.
    pub(crate) open_p0: usize,
    pub(crate) open_p1: usize,
}

impl TasksStats {
    fn collect(tasks: &[Task]) -> Self {
        let mut stats = Self {
            total: tasks.len(),
            ..Self::default()
        };
        for task in tasks {
            stats.by_status[status_index(task.status)] += 1;
            stats.by_priority[priority_index(task.priority)] += 1;
            if !matches!(task.status, Status::Done | Status::Dropped) {
                match task.priority {
                    Priority::P0 => stats.open_p0 += 1,
                    Priority::P1 => stats.open_p1 += 1,
                    _ => {}
                }
            }
        }
        stats
    }
}

/// Recent task movement: created and updated counts, plus the newest tasks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Activity {
    pub(crate) created_7d: usize,
    pub(crate) created_30d: usize,
    pub(crate) updated_7d: usize,
    pub(crate) updated_30d: usize,
    pub(crate) newest: Vec<RecentTask>,
}

/// One row of Activity's newest list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecentTask {
    pub(crate) id: String,
    /// The slug when the task has one, else its title.
    pub(crate) name: String,
    pub(crate) status: Status,
    /// A compact relative age, such as `3m ago`, `5h ago`, or `2d ago`.
    pub(crate) age: String,
}

impl Activity {
    fn collect(tasks: &[Task], now_ms: i64) -> Self {
        let mut activity = Self::default();
        for task in tasks {
            if within(now_ms, task.created, WEEK_MS) {
                activity.created_7d += 1;
            }
            if within(now_ms, task.created, MONTH_MS) {
                activity.created_30d += 1;
            }
            if within(now_ms, task.updated, WEEK_MS) {
                activity.updated_7d += 1;
            }
            if within(now_ms, task.updated, MONTH_MS) {
                activity.updated_30d += 1;
            }
        }

        let mut newest: Vec<&Task> = tasks.iter().collect();
        newest.sort_by(|left, right| {
            right
                .updated
                .cmp(&left.updated)
                .then_with(|| left.id.cmp(&right.id))
        });
        activity.newest = newest
            .into_iter()
            .take(NEWEST)
            .map(|task| RecentTask {
                id: task.id.clone(),
                name: task.slug.clone().unwrap_or_else(|| task.title.clone()),
                status: task.status,
                age: age(now_ms, task.updated),
            })
            .collect();
        activity
    }
}

fn specs(root: &Path) -> Result<SpecsStats, Error> {
    let specs_dir = root.join("specs");
    if !specs_dir.is_dir() {
        return Ok(SpecsStats::default());
    }
    let files = crate::list::collect_ordered(&specs_dir)?;
    let report = crate::list::stats_report(&specs_dir, &files)?;
    let mut totals = SpecsStats::default();
    for file in &report.files {
        totals.files += 1;
        totals.lines += file.metrics.lines;
        totals.words += file.metrics.words;
        totals.open_remarks += file.metrics.open_remarks;
        totals.checked += file.checked;
        totals.unchecked += file.unchecked;
    }
    Ok(totals)
}

fn status_index(status: Status) -> usize {
    match status {
        Status::Draft => 0,
        Status::Ready => 1,
        Status::InProgress => 2,
        Status::Approval => 3,
        Status::Blocked => 4,
        Status::Done => 5,
        Status::Dropped => 6,
    }
}

fn priority_index(priority: Priority) -> usize {
    match priority {
        Priority::P0 => 0,
        Priority::P1 => 1,
        Priority::P2 => 2,
        Priority::P3 => 3,
    }
}

/// Whether `at` falls in the window that ends at `now_ms`.
fn within(now_ms: i64, at: i64, window: i64) -> bool {
    at <= now_ms && now_ms - at <= window
}

/// A compact age: `just now`, minutes, hours, or days.
pub(super) fn age(now_ms: i64, at: i64) -> String {
    let minutes = (now_ms - at).max(0) / 60_000;
    if minutes < 1 {
        "just now".to_string()
    } else if minutes < 60 {
        format!("{minutes}m ago")
    } else if minutes < 24 * 60 {
        format!("{}h ago", minutes / 60)
    } else {
        format!("{}d ago", minutes / (24 * 60))
    }
}

fn units_left(units: usize) -> String {
    match units {
        0 => "no units".to_string(),
        1 => "1 unit left".to_string(),
        n => format!("{n} units left"),
    }
}

/// The files pane's status colors, applied to a stored task's status.
fn status_style(theme: &Theme, status: Status) -> Style {
    match status {
        Status::Draft => theme.task_draft,
        Status::Ready => theme.task_ready,
        Status::InProgress => theme.task_in_progress,
        Status::Approval => theme.task_approval,
        Status::Blocked => theme.task_blocked,
        Status::Done => theme.task_done.dim(),
        Status::Dropped => theme.task_dropped.dim(),
    }
}

fn section(lines: &mut Vec<Line<'static>>, title: &'static str, theme: &Theme) {
    lines.push(Line::styled(title, theme.heading));
}

fn stat(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    value: impl std::fmt::Display,
    style: Style,
) {
    lines.push(Line::from(vec![
        Span::styled(format!("  {:<width$}", label, width = LABEL), style),
        Span::raw(value.to_string()),
    ]));
}

fn offline(lines: &mut Vec<Line<'static>>, theme: &Theme) {
    lines.push(Line::styled("  store offline", theme.muted));
}

#[cfg(test)]
mod tests {
    use std::fs;

    use specdev_api::task::{Kind, Risk};
    use tempfile::TempDir;

    use super::*;

    const NOW: i64 = 100 * DAY_MS;

    fn theme() -> Theme {
        Theme::resolve(&crate::config::Palette::default()).unwrap()
    }

    fn task(
        id: &str,
        slug: Option<&str>,
        title: &str,
        status: Status,
        priority: Priority,
        created: i64,
        updated: i64,
    ) -> Task {
        Task {
            id: id.into(),
            project: "specdev".into(),
            slug: slug.map(str::to_string),
            title: title.into(),
            kind: Kind::Feature,
            status,
            stage: None,
            priority,
            risk: Risk::Safe,
            grade: None,
            labels: Vec::new(),
            assignee: None,
            parent: None,
            source: None,
            scope: Vec::new(),
            body: String::new(),
            goal: String::new(),
            plan: String::new(),
            acceptance: String::new(),
            review: String::new(),
            summary: String::new(),
            attempts: 0,
            blocked_reason: None,
            approved: false,
            approved_scope: Vec::new(),
            baseline: Vec::new(),
            created,
            updated,
            version: 1,
        }
    }

    fn fixture() -> TempDir {
        let root = TempDir::new().unwrap();
        let specs = root.path().join("specs");
        fs::create_dir_all(specs.join("tracks")).unwrap();
        fs::write(
            specs.join("overview.md"),
            "# Overview\n\n- [x] done\n- [ ] open\n- [x] also done\n\n^^^ check this\n",
        )
        .unwrap();
        fs::write(specs.join("ctx.md"), "# Context\n\n- [ ] later\n").unwrap();
        fs::write(
            specs.join("tracks/alpha.md"),
            "# Track: alpha\n\n## Goal\n\nSomething to do.\n\n## Units\n\n### First unit\n\n- [ ] one\n\n### Second unit\n\n- [ ] two\n\n### Third unit\n\n- [ ] three\n",
        )
        .unwrap();
        root
    }

    fn tasks() -> Vec<Task> {
        vec![
            task(
                "aaaa",
                Some("first-task"),
                "First task",
                Status::Draft,
                Priority::P0,
                NOW - 2 * DAY_MS,
                NOW - 2 * 60_000,
            ),
            task(
                "bbbb",
                None,
                "Second task",
                Status::Ready,
                Priority::P1,
                NOW - 10 * DAY_MS,
                NOW - 5 * 3_600_000,
            ),
            task(
                "cccc",
                Some("done-task"),
                "Done task",
                Status::Done,
                Priority::P2,
                NOW - 40 * DAY_MS,
                NOW - 3 * DAY_MS,
            ),
            task(
                "dddd",
                None,
                "Blocked task",
                Status::Blocked,
                Priority::P1,
                NOW - 6 * DAY_MS,
                NOW - 20 * DAY_MS,
            ),
            task(
                "eeee",
                None,
                "Working task",
                Status::InProgress,
                Priority::P0,
                NOW - 29 * DAY_MS,
                NOW - 29 * DAY_MS,
            ),
            task(
                "ffff",
                None,
                "Old task",
                Status::Dropped,
                Priority::P3,
                NOW - 31 * DAY_MS,
                NOW - 31 * DAY_MS,
            ),
        ]
    }

    fn rendered(lines: &[Line<'static>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect()
    }

    fn stat(lines: &[String], label: &str) -> String {
        let needle = format!("{label} ");
        lines
            .iter()
            .find_map(|line| {
                line.trim_start()
                    .strip_prefix(&needle)
                    .map(|rest| rest.trim().to_string())
            })
            .unwrap_or_else(|| panic!("no `{label}` line in {lines:?}"))
    }

    #[test]
    fn collect_counts_specs_tracks_and_tasks() {
        let root = fixture();
        let tasks = tasks();
        let stats = ProjectStats::collect(root.path(), Some(&tasks), NOW).unwrap();

        assert_eq!(
            stats.specs,
            SpecsStats {
                files: 2,
                lines: 10,
                words: 22,
                open_remarks: 1,
                checked: 2,
                unchecked: 2,
            }
        );
        assert_eq!(
            stats.tracks,
            [TrackStat {
                slug: "alpha".into(),
                units: 3,
            }]
        );

        let tasks_stats = stats.tasks.unwrap();
        assert_eq!(tasks_stats.total, 6);
        assert_eq!(tasks_stats.by_status, [1, 1, 1, 0, 1, 1, 1]);
        assert_eq!(tasks_stats.by_priority, [2, 2, 1, 1]);
        assert_eq!(tasks_stats.open_p0, 2);
        assert_eq!(tasks_stats.open_p1, 2);

        let activity = stats.activity.unwrap();
        assert_eq!(activity.created_7d, 2);
        assert_eq!(activity.created_30d, 4);
        assert_eq!(activity.updated_7d, 3);
        assert_eq!(activity.updated_30d, 5);
        assert_eq!(
            activity
                .newest
                .iter()
                .map(|recent| recent.id.as_str())
                .collect::<Vec<_>>(),
            ["aaaa", "bbbb", "cccc", "dddd", "eeee"]
        );
        assert_eq!(
            activity
                .newest
                .iter()
                .map(|recent| recent.age.as_str())
                .collect::<Vec<_>>(),
            ["2m ago", "5h ago", "3d ago", "20d ago", "29d ago"]
        );
    }

    #[test]
    fn lines_show_every_section_and_the_numbers() {
        let root = fixture();
        let tasks = tasks();
        let stats = ProjectStats::collect(root.path(), Some(&tasks), NOW).unwrap();
        let lines = stats.lines(&theme());
        let text = rendered(&lines);

        for title in ["Specs", "Tracks", "Tasks", "Activity"] {
            assert!(text.contains(&title.to_string()), "missing {title}");
        }
        assert_eq!(stat(&text, "files"), "2");
        assert_eq!(stat(&text, "lines"), "10");
        assert_eq!(stat(&text, "words"), "22");
        assert_eq!(stat(&text, "checkboxes"), "2 done, 2 open");
        assert_eq!(stat(&text, "remarks"), "1 open");
        assert_eq!(stat(&text, "open"), "1");
        assert!(
            text.iter()
                .any(|line| line.contains("alpha") && line.contains("3 units left"))
        );
        assert_eq!(stat(&text, "total"), "6");
        assert_eq!(stat(&text, "draft"), "1");
        assert_eq!(stat(&text, "ready"), "1");
        assert_eq!(stat(&text, "in-progress"), "1");
        assert_eq!(stat(&text, "approval"), "0");
        assert_eq!(stat(&text, "blocked"), "1");
        assert_eq!(stat(&text, "done"), "1");
        assert_eq!(stat(&text, "dropped"), "1");
        assert_eq!(stat(&text, "p0"), "2");
        assert_eq!(stat(&text, "p1"), "2");
        assert_eq!(stat(&text, "p2"), "1");
        assert_eq!(stat(&text, "p3"), "1");
        assert_eq!(stat(&text, "open P0"), "2");
        assert_eq!(stat(&text, "open P1"), "2");
        assert_eq!(stat(&text, "created"), "2 in 7d, 4 in 30d");
        assert_eq!(stat(&text, "updated"), "3 in 7d, 5 in 30d");
        assert!(text.iter().any(|line| line.contains("first-task")));
        assert!(text.iter().any(|line| line.contains("2m")));
        assert!(!text.iter().any(|line| line.contains("Old task")));
    }

    #[test]
    fn a_stale_cache_marks_the_tasks_heading() {
        let root = fixture();
        let tasks = tasks();
        let mut stats =
            ProjectStats::collect(root.path(), Some(&tasks), NOW).unwrap();
        let text = rendered(&stats.lines(&theme()));
        assert!(text.iter().any(|line| line.trim() == "Tasks"), "{text:?}");

        stats.tasks_cached = true;
        let text = rendered(&stats.lines(&theme()));
        assert!(
            text.iter().any(|line| line.trim() == "Tasks  (cached)"),
            "{text:?}"
        );
        // The numbers stay: a stale cache is still a count.
        assert_eq!(stat(&text, "total"), "6");
    }

    #[test]
    fn task_statuses_use_the_files_pane_colors() {
        let root = fixture();
        let tasks = tasks();
        let stats = ProjectStats::collect(root.path(), Some(&tasks), NOW).unwrap();
        let theme = theme();
        let lines = stats.lines(&theme);
        let draft = lines
            .iter()
            .find(|line| {
                line.spans
                    .first()
                    .is_some_and(|span| span.content.starts_with("  draft"))
            })
            .unwrap();
        assert_eq!(draft.spans[0].style.fg, theme.task_draft.fg);

        let done = lines
            .iter()
            .find(|line| {
                line.spans
                    .first()
                    .is_some_and(|span| span.content.starts_with("  done"))
            })
            .unwrap();
        assert_eq!(done.spans[0].style.fg, theme.task_done.fg);
    }

    #[test]
    fn offline_store_shows_placeholders() {
        let root = fixture();
        let stats = ProjectStats::collect(root.path(), None, NOW).unwrap();
        let text = rendered(&stats.lines(&theme()));

        assert_eq!(stat(&text, "files"), "2");
        assert!(text.contains(&"Tasks".to_string()));
        assert!(text.contains(&"Activity".to_string()));
        assert_eq!(
            text.iter()
                .filter(|line| line.trim() == "store offline")
                .count(),
            2
        );
        assert!(!text.iter().any(|line| line.contains("total")));
        assert!(!text.iter().any(|line| line.contains("newest")));
    }

    #[test]
    fn a_missing_specs_directory_collects_empty_specs_and_tracks() {
        let root = TempDir::new().unwrap();
        let stats = ProjectStats::collect(root.path(), None, NOW).unwrap();
        assert_eq!(stats.specs, SpecsStats::default());
        assert!(stats.tracks.is_empty());
    }
}

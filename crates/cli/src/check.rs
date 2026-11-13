//! `specdev check`: validates every task file against the task contract and
//! its own `## Log`, the generated `_index.md`, and the spec-level rules
//! `status` reports. Any error exits 1; warnings alone exit 0.

use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::Error;
use crate::config::Config;
use crate::diag::{Diagnostic, Severity};
use crate::fmt;
use crate::md;
use crate::output::{self, Format, Report};
use crate::quality;
use crate::status;
use crate::task::{
    INDEX_FILE, LogEvent, Status, TASKS_DIR, Task, TaskId, TaskStore,
};
use crate::task::{done, transition};
use crate::vcs;

pub fn run(
    root: &Path,
    staged: bool,
    verbose: bool,
    format: Format,
) -> Result<(), Error> {
    if !root.join("specs").is_dir() {
        return Err(Error::Usage(
            "No specs/ directory found. Run `specdev init` first.".to_string(),
        ));
    }
    let config = Config::load(root)?;
    let store = if root.join(TASKS_DIR).is_dir() {
        Some(TaskStore::open(root)?)
    } else {
        None
    };

    let mut diagnostics = Vec::new();
    if let Some(store) = &store {
        diagnostics.extend(check_store(store, &config, root)?);
        diagnostics.extend(scope_check(store, &config, root, staged));
    }
    diagnostics.extend(status::spec_diagnostics(root)?);
    diagnostics.extend(quality::spec_diagnostics(root, &config)?);
    diagnostics.extend(crate::track::diagnostics(root)?);
    diagnostics.extend(fmt::unformatted(root)?);
    diagnostics.extend(ctx_task_refs(root, store.as_ref())?);

    let errors = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let warnings = diagnostics.len() - errors;
    let summarized = if verbose {
        0
    } else {
        summarize_unchanged_size_warnings(root, &mut diagnostics)
    };
    // Errors first; the sort is stable, so each group keeps its order.
    diagnostics.sort_by_key(|d| d.severity != Severity::Error);
    let report = CheckReport {
        warnings,
        errors,
        summarized,
        diagnostics,
    };
    output::emit(&report, format)?;
    match errors {
        0 => Ok(()),
        n => Err(Error::CheckFailed(n)),
    }
}

/// Every task in `specs/tasks/` and `done/`, plus the repo-wide rules.
fn check_store(
    store: &TaskStore,
    config: &Config,
    root: &Path,
) -> Result<Vec<Diagnostic>, Error> {
    let mut diags: Vec<Diagnostic> = store
        .problems
        .iter()
        .map(|d| d.clone().with_severity(Severity::Error))
        .collect();
    for task in &store.tasks {
        diags.extend(check_task(task, store, config, root, false));
    }
    for task in &store.done {
        diags.extend(check_task(task, store, config, root, true));
    }

    let active: Vec<&Task> = store
        .tasks
        .iter()
        .filter(|t| t.front.status.holds_slot())
        .collect();
    if active.len() > 1 {
        let ids: Vec<String> =
            active.iter().map(|t| t.front.id.to_string()).collect();
        for task in &active {
            diags.push(Diagnostic::error(
                &task.path,
                None,
                "active-tasks",
                format!(
                    "{} tasks are in progress ({}); only one may be",
                    active.len(),
                    ids.join(", ")
                ),
            ));
        }
    }

    // `init` creates `specs/tasks/` without an index; that's fine until the
    // first task exists.
    let index = store.dir.join(INDEX_FILE);
    let current = fs::read_to_string(&index).ok();
    let no_tasks = store.tasks.is_empty() && store.done.is_empty();
    let fresh = current.is_none() && no_tasks;
    if !fresh && current.as_deref() != Some(store.render_index().as_str()) {
        let what = if current.is_some() {
            "out of date"
        } else {
            "missing"
        };
        diags.push(Diagnostic::error(
            index,
            None,
            "index-stale",
            format!("{what}; run `specdev task index`"),
        ));
    }
    Ok(diags)
}

/// The per-task rules; state commands run it before and after a change and
/// refuse changes that add errors. Whether the task is archived follows from
/// where its file lives, so `task done` checks the moved file.
pub fn task_diagnostics(
    task: &Task,
    store: &TaskStore,
    config: &Config,
    root: &Path,
) -> Vec<Diagnostic> {
    let archived = task.path.parent() == Some(store.done_dir().as_path());
    check_task(task, store, config, root, archived)
}

fn check_task(
    task: &Task,
    store: &TaskStore,
    config: &Config,
    root: &Path,
    archived: bool,
) -> Vec<Diagnostic> {
    let front = &task.front;
    let mut diags = Vec::new();
    let mut error = |code: &'static str, msg: String| {
        diags.push(Diagnostic::error(&task.path, None, code, msg));
    };

    let stem = task.path.file_stem().unwrap_or_default().to_string_lossy();
    if stem != front.id.to_string() {
        error(
            "id-filename",
            format!("id `{}` doesn't match the file name `{stem}.md`", front.id),
        );
    }
    let in_progress = front.status == Status::InProgress;
    if in_progress != front.stage.is_some() {
        error(
            "stage",
            "`stage` is required iff status is `in-progress`".to_string(),
        );
    }
    let blocked = front.status == Status::Blocked;
    if blocked != front.blocked_reason.is_some() {
        error(
            "blocked-reason",
            "`blocked_reason` is required iff status is `blocked`".to_string(),
        );
    }
    if archived && !front.status.is_closed() {
        error(
            "done-status",
            format!("in done/ but status is `{}`", front.status),
        );
    }
    if !archived && front.status.is_closed() {
        error(
            "not-archived",
            format!(
                "status is `{}` but the file isn't in done/; close tasks with `specdev task done` or `specdev task drop`",
                front.status
            ),
        );
    }

    let outline = md::outline(&task.body);
    for section in &config.task.required_sections {
        if outline.section(section).is_none() {
            error(
                "section-missing",
                format!("missing required section `## {section}`"),
            );
        }
    }
    for dep in &front.depends {
        if *dep == front.id {
            error("depends", "a task can't depend on itself".to_string());
        } else if store.find(&dep.to_string()).is_none() {
            error("depends", format!("depends on unknown task `{dep}`"));
        }
    }
    if let Some(grade) = &front.grade
        && !config.quality.grade.contains_key(grade)
    {
        error(
            "grade",
            format!(
                "unknown grade `{grade}` (configured: {}); set one with `specdev task set {} grade <name>`",
                config.quality.grade_names().join(", "),
                front.id
            ),
        );
    }

    if !archived && !front.status.is_closed() {
        diags.extend(completeness(task, &outline));
        diags.extend(scope_lint(task, root));
        diags.extend(quality::diagnostics(
            &task.path,
            &task.render(),
            quality::Kind::Task,
            Some(front.scope.len()),
            front.grade.as_deref(),
            config,
        ));
    }
    if front.status == Status::Approval && done::summary(task).is_none() {
        diags.push(Diagnostic::warning(
            &task.path,
            None,
            "summary-missing",
            "add a one-line `## Summary`; `specdev task done` turns it into the CHANGELOG entry",
        ));
    }
    diags.extend(log_consistency(task));
    diags
}

/// Empty scope / Plan / Acceptance: warnings while a task is still being
/// written (draft) or parked (blocked), errors once it is approved.
fn completeness(task: &Task, outline: &md::Outline) -> Vec<Diagnostic> {
    let severity = match task.front.status {
        Status::Draft | Status::Blocked => Severity::Warning,
        _ => Severity::Error,
    };
    let mut diags = Vec::new();
    let mut push = |code: &'static str, msg: &str| {
        diags.push(
            Diagnostic::error(&task.path, None, code, msg).with_severity(severity),
        );
    };
    if task.front.scope.is_empty() {
        push(
            "scope-empty",
            "`scope` is empty; list the files this task may change",
        );
    }
    for (section, code) in
        [("Plan", "plan-empty"), ("Acceptance", "acceptance-empty")]
    {
        if outline.section(section).is_some()
            && outline.checkbox_counts_in(section).1 == 0
        {
            push(code, &format!("`## {section}` has no checkbox items"));
        }
    }
    diags
}

/// Scope entries: never match everything; point at paths that exist or at
/// new files in an existing directory.
fn scope_lint(task: &Task, root: &Path) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    for entry in &task.front.scope {
        if matches!(entry.as_str(), "*" | "**" | "**/*") {
            diags.push(Diagnostic::error(
                &task.path,
                None,
                "scope-glob",
                format!("scope entry `{entry}` matches everything; list files"),
            ));
            continue;
        }
        if let Err(e) = glob::Pattern::new(entry) {
            diags.push(Diagnostic::error(
                &task.path,
                None,
                "scope-glob",
                format!("scope entry `{entry}` is not a valid glob: {e}"),
            ));
            continue;
        }
        let literal = entry
            .split(['*', '?', '['])
            .next()
            .unwrap_or_default()
            .trim_end_matches('/');
        if literal.is_empty() {
            continue;
        }
        let path = Path::new(literal);
        let parent_exists = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .is_none_or(|p| root.join(p).exists());
        if !root.join(path).exists() && !parent_exists {
            diags.push(Diagnostic::warning(
                &task.path,
                None,
                "scope-path",
                format!("scope entry `{entry}`: neither `{literal}` nor its directory exists"),
            ));
        }
    }
    diags
}

/// Changed files (from git) against the scope of the in-progress task, or,
/// when none is in progress, of the tasks awaiting approval (a file any of
/// them covers is fine). `--staged` (the pre-commit hook) warns, and so does
/// the working tree while `[task] explicit_only = true` (default) — a small
/// direct fix shouldn't pressure the agent into creating structure (#19);
/// `explicit_only = false` makes working-tree violations errors.
fn scope_check(
    store: &TaskStore,
    config: &Config,
    root: &Path,
    staged: bool,
) -> Vec<Diagnostic> {
    let of = |status: Status| -> Vec<&Task> {
        store
            .tasks
            .iter()
            .filter(|t| t.front.status == status)
            .collect()
    };
    let in_progress = of(Status::InProgress);
    let owners = match in_progress.len() {
        0 => of(Status::Approval),
        1 => in_progress,
        // Several: `active-tasks` reports it.
        _ => return Vec::new(),
    };
    let Some(first) = owners.first() else {
        return Vec::new();
    };
    let others: Vec<&Task> = store
        .tasks
        .iter()
        .filter(|t| t.front.id != first.front.id)
        .collect();
    match vcs::changed_files(root, staged) {
        vcs::Changes::Files(changed) => {
            let severity = if staged || config.task.explicit_only {
                Severity::Warning
            } else {
                Severity::Error
            };
            let violations = |task: &Task| {
                let changed = without_baseline(task, root, &changed);
                scope_violations(
                    task,
                    root,
                    &changed,
                    &config.scope.always_allowed,
                    severity,
                    &others,
                )
            };
            let mut diags = violations(first);
            for task in &owners[1..] {
                let theirs: Vec<_> =
                    violations(task).into_iter().map(|d| d.file).collect();
                diags.retain(|d| theirs.contains(&d.file));
            }
            diags
        }
        vcs::Changes::Unavailable(reason) => vec![Diagnostic::warning(
            &first.path,
            None,
            "scope-skipped",
            format!("scope check skipped: {reason}"),
        )],
    }
}

/// Files specdev and the spec workflow write, never part of a task's scope:
/// everything under `specs/`, and the root `CHANGELOG.md` (`task done`).
pub(crate) fn specdev_owned(path: &str) -> bool {
    path.starts_with("specs/") || path == done::CHANGELOG
}

/// `changed` minus the files in the task's latest `baseline` log entry whose
/// content is still what it was then: earlier work, not this task's. Once
/// such a file changes again it counts.
fn without_baseline(task: &Task, root: &Path, changed: &[String]) -> Vec<String> {
    let Some(baseline) = task.log.iter().rev().find_map(|e| match &e.event {
        LogEvent::Baseline(files) => Some(files),
        _ => None,
    }) else {
        return changed.to_vec();
    };
    let candidates: Vec<String> = changed
        .iter()
        .filter(|p| baseline.iter().any(|(b, _)| b == *p))
        .cloned()
        .collect();
    let Ok(now) = vcs::fingerprints(root, &candidates) else {
        return changed.to_vec();
    };
    changed
        .iter()
        .filter(|p| {
            !now.iter()
                .any(|entry| baseline.contains(entry) && entry.0 == **p)
        })
        .cloned()
        .collect()
}

/// Changed paths (relative to `root`) that neither the task's scope, `specs/`,
/// nor the project's `always_allowed` globs cover. When another open task's
/// scope does cover the path, the message says so — the change usually
/// belongs to that task, not this one.
fn scope_violations(
    task: &Task,
    root: &Path,
    changed: &[String],
    always_allowed: &[String],
    severity: Severity,
    others: &[&Task],
) -> Vec<Diagnostic> {
    let id = &task.front.id;
    changed
        .iter()
        .filter(|path| {
            !specdev_owned(path)
                && !always_allowed.iter().any(|e| covers(e, path))
                && !task.front.scope.iter().any(|e| covers(e, path))
        })
        .map(|path| {
            let owners: Vec<String> = others
                .iter()
                .filter(|o| o.front.scope.iter().any(|e| covers(e, path)))
                .map(|o| format!("`{}` ({})", o.front.id, o.front.status))
                .collect();
            let owners = if owners.is_empty() {
                String::new()
            } else {
                format!("; in scope of {}", owners.join(", "))
            };
            Diagnostic::error(
                root.join(path),
                None,
                "out-of-scope",
                format!(
                    "changed but not in the scope of `{id}`{owners}; if the task needs it: `specdev task scope {id} add {path} --reason \"...\"`"
                ),
            )
            .with_severity(severity)
        })
        .collect()
}

/// Whether a scope entry covers `path`: a glob match (`*` stays inside a
/// directory, `**` crosses), or for a plain entry the path itself or
/// anything under it.
pub(crate) fn covers(entry: &str, path: &str) -> bool {
    let entry = entry.strip_prefix("./").unwrap_or(entry);
    if !entry.contains(['*', '?', '[']) {
        let entry = entry.trim_end_matches('/');
        return path == entry
            || path
                .strip_prefix(entry)
                .is_some_and(|rest| rest.starts_with('/'));
    }
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    glob::Pattern::new(entry).is_ok_and(|p| p.matches_with(path, options))
}

/// Frontmatter must equal the state its `## Log` replays to.
fn log_consistency(task: &Task) -> Vec<Diagnostic> {
    let (replayed, mut diags) = transition::replay(task);
    if diags.iter().any(|d| d.code == "log-missing") {
        return diags;
    }
    let front = &task.front;
    let mut mismatch = |what: &str, front_value: String, log_value: String| {
        diags.push(Diagnostic::error(
            &task.path,
            None,
            "log-mismatch",
            format!(
                "frontmatter {what} is `{front_value}` but the log replays to `{log_value}`; change state with specdev commands, not by hand"
            ),
        ));
    };
    if task.position() != replayed.position {
        mismatch(
            "status",
            task.position().to_string(),
            replayed.position.to_string(),
        );
    }
    if front.attempts != replayed.attempts {
        mismatch(
            "attempts",
            front.attempts.to_string(),
            replayed.attempts.to_string(),
        );
    }
    if front.status == Status::Blocked
        && front.blocked_reason.is_some()
        && front.blocked_reason != replayed.blocked_reason
    {
        mismatch(
            "blocked_reason",
            front.blocked_reason.clone().unwrap_or_default(),
            replayed.blocked_reason.clone().unwrap_or_default(),
        );
    }
    if let Some(approved) = &replayed.scope {
        let mut want = approved.clone();
        let mut have = front.scope.clone();
        want.sort();
        have.sort();
        if want != have {
            mismatch("scope", have.join(", "), want.join(", "));
        }
    }
    diags
}

/// `specs/tasks/<id>.md` references in `ctx.md` (outside code blocks) that
/// point at a task which isn't active.
fn ctx_task_refs(
    root: &Path,
    store: Option<&TaskStore>,
) -> Result<Vec<Diagnostic>, Error> {
    let path = root.join("specs").join("ctx.md");
    let (Some(store), true) = (store, path.exists()) else {
        return Ok(Vec::new());
    };
    let content = fs::read_to_string(&path)?;
    let outline = md::outline(&content);
    let prefix = format!("{TASKS_DIR}/");
    let mut diags = Vec::new();
    for (i, line) in content.lines().enumerate() {
        if outline.is_in_code(i + 1) {
            continue;
        }
        for (start, _) in line.match_indices(&prefix) {
            let rest = &line[start + prefix.len()..];
            let Some(id) = rest
                .split_once(".md")
                .and_then(|(id, _)| id.parse::<TaskId>().ok())
            else {
                continue;
            };
            if let Some(task) = store.find(&id.to_string())
                && !task.front.status.is_active()
            {
                diags.push(Diagnostic::warning(
                    &path,
                    Some(i + 1),
                    "ctx-task-inactive",
                    format!(
                        "points at task `{id}`, which is `{}`, not active",
                        task.position()
                    ),
                ));
            }
        }
    }
    Ok(diags)
}

#[derive(Serialize)]
struct CheckReport {
    diagnostics: Vec<Diagnostic>,
    errors: usize,
    warnings: usize,
    /// Size warnings for files without uncommitted changes, counted in
    /// `warnings` but not listed (`--verbose` lists them).
    summarized: usize,
}

impl Report for CheckReport {
    fn text(&self) -> String {
        if self.errors + self.warnings == 0 {
            return "OK".to_string();
        }
        let mut out: Vec<String> =
            self.diagnostics.iter().map(ToString::to_string).collect();
        if self.summarized > 0 {
            out.push(format!(
                "{} existing size {} in unchanged files (`specdev check --verbose` lists them)",
                self.summarized,
                plural(self.summarized, "warning")
            ));
        }
        out.push(format!(
            "{} {}, {} {}",
            self.errors,
            plural(self.errors, "error"),
            self.warnings,
            plural(self.warnings, "warning")
        ));
        out.join("\n")
    }
}

/// Drop `quality-*` warnings for files git reports unchanged: they predate
/// the current work and repeating them reads like a regression. Returns how
/// many were dropped. Without git nothing is dropped.
fn summarize_unchanged_size_warnings(
    root: &Path,
    diagnostics: &mut Vec<Diagnostic>,
) -> usize {
    let vcs::Changes::Files(changed) = vcs::changed_files(root, false) else {
        return 0;
    };
    let before = diagnostics.len();
    diagnostics.retain(|d| {
        let size_warning =
            d.severity == Severity::Warning && d.code.starts_with("quality-");
        let file = d.file.strip_prefix(root).unwrap_or(&d.file);
        !size_warning || changed.iter().any(|c| Path::new(c) == file)
    });
    before - diagnostics.len()
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        word.to_string()
    } else {
        format!("{word}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const VALID_READY: &str = "\
---
id: 0001-a
status: ready
scope: [src/a.rs]
created: 2026-10-03
---
# Task: a

## Plan

- [ ] do it

## Acceptance

- [ ] cargo test

## Log

- 2026-10-03 created: a
- 2026-10-03 advance draft → ready
- 2026-10-03 scope approved: src/a.rs
";

    /// A project dir with `src/`, the given task files, and a fresh index.
    fn project(files: &[(&str, &str)]) -> TempDir {
        let tmp = TempDir::new().unwrap();
        let tasks = tmp.path().join(TASKS_DIR);
        fs::create_dir_all(tasks.join("done")).unwrap();
        fs::create_dir_all(tmp.path().join("src")).unwrap();
        for (name, content) in files {
            fs::write(tasks.join(name), content).unwrap();
        }
        let store = TaskStore::open(tmp.path()).unwrap();
        store.write_index().unwrap();
        tmp
    }

    fn codes(tmp: &TempDir) -> Vec<(&'static str, Severity)> {
        let store = TaskStore::open(tmp.path()).unwrap();
        check_store(&store, &Config::default(), tmp.path())
            .unwrap()
            .iter()
            .map(|d| (d.code, d.severity))
            .collect()
    }

    use Severity::{Error as E, Warning as W};

    #[test]
    fn valid_ready_task_passes() {
        let tmp = project(&[("0001-a.md", VALID_READY)]);
        assert_eq!(codes(&tmp), []);
    }

    #[test]
    fn hand_edited_status_is_a_log_mismatch() {
        let edited = VALID_READY.replace("status: ready", "status: draft");
        let tmp = project(&[("0001-a.md", &edited)]);
        assert_eq!(codes(&tmp), [("log-mismatch", E)]);
    }

    #[test]
    fn hand_edited_scope_after_approval_is_caught() {
        let edited =
            VALID_READY.replace("scope: [src/a.rs]", "scope: [src/a.rs, src/b.rs]");
        let tmp = project(&[("0001-a.md", &edited)]);
        assert_eq!(codes(&tmp), [("log-mismatch", E)]);
    }

    #[test]
    fn fresh_draft_only_warns() {
        let draft = "---\nid: 0001-a\nstatus: draft\nscope: []\ncreated: 2026-10-03\n---\n# Task: a\n\n## Plan\n\n## Acceptance\n\n## Log\n\n- 2026-10-03 created: a\n";
        let tmp = project(&[("0001-a.md", draft)]);
        assert_eq!(
            codes(&tmp),
            [
                ("scope-empty", W),
                ("plan-empty", W),
                ("acceptance-empty", W)
            ]
        );
    }

    #[test]
    fn completeness_is_an_error_once_ready() {
        let empty = VALID_READY.replace("- [ ] cargo test\n", "");
        let tmp = project(&[("0001-a.md", &empty)]);
        assert_eq!(codes(&tmp), [("acceptance-empty", E)]);
    }

    #[test]
    fn structural_rules() {
        let bad = VALID_READY
            .replace("id: 0001-a", "id: 0001-b")
            .replace(
                "status: ready\n",
                "status: ready\nstage: verify\ndepends: [0009-nope]\n",
            )
            .replace("## Plan\n\n- [ ] do it\n\n", "")
            .replace(
                "scope: [src/a.rs]",
                "scope: [src/a.rs, \"**\", nowhere/x.rs]",
            )
            .replace("approved: src/a.rs", "approved: src/a.rs, **, nowhere/x.rs");
        let tmp = project(&[("0001-a.md", &bad)]);
        assert_eq!(
            codes(&tmp),
            [
                ("id-filename", E),
                ("stage", E),
                ("section-missing", E),
                ("depends", E),
                ("scope-glob", E),
                ("scope-path", W),
                ("log-mismatch", E),
            ]
        );
    }

    #[test]
    fn repo_wide_rules() {
        let active = |id: &str| {
            format!(
                "{}- 2026-10-03 advance ready → in-progress/implement\n",
                VALID_READY.replace("0001-a", id)
            )
            .replace("status: ready", "status: in-progress\nstage: implement")
        };
        let tmp = project(&[
            ("0001-a.md", &active("0001-a")),
            ("0002-b.md", &active("0002-b")),
        ]);
        fs::write(tmp.path().join(TASKS_DIR).join("0003-broken.md"), "nope\n")
            .unwrap();
        fs::write(
            tmp.path().join(TASKS_DIR).join("done/0000-old.md"),
            VALID_READY.replace("0001-a", "0000-old"),
        )
        .unwrap();
        assert_eq!(
            codes(&tmp),
            [
                ("frontmatter", E),
                ("done-status", E),
                ("active-tasks", E),
                ("active-tasks", E),
                ("index-stale", E),
            ]
        );
    }

    #[test]
    fn ctx_pointing_at_inactive_task_warns() {
        let tmp = project(&[("0001-a.md", VALID_READY)]);
        fs::write(
            tmp.path().join("specs/ctx.md"),
            "# Ctx\n\nActive: specs/tasks/0001-a.md\n\n```\nspecs/tasks/0001-a.md\n```\n",
        )
        .unwrap();
        let store = TaskStore::open(tmp.path()).unwrap();
        let diags = ctx_task_refs(tmp.path(), Some(&store)).unwrap();
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert_eq!(
            (diags[0].code, diags[0].line),
            ("ctx-task-inactive", Some(3))
        );
    }

    #[test]
    fn scope_entries_cover_paths() {
        for (entry, path) in [
            ("src/a.rs", "src/a.rs"),
            ("./src/a.rs", "src/a.rs"),
            ("src/*.rs", "src/a.rs"),
            ("src/**/*.rs", "src/task/state.rs"),
            ("src/**/*.rs", "src/a.rs"),
            ("src/task", "src/task/state.rs"),
            ("src/task/", "src/task/state.rs"),
            ("Cargo.lock", "Cargo.lock"),
        ] {
            assert!(covers(entry, path), "{entry} should cover {path}");
        }
        for (entry, path) in [
            ("src/a.rs", "src/a.rs.bak"),
            ("src/*.rs", "src/task/state.rs"),
            ("src/task", "src/tasks.rs"),
            ("src/task", "src/taskx/a.rs"),
            ("src/[", "src/["),
        ] {
            assert!(!covers(entry, path), "{entry} should not cover {path}");
        }
    }

    #[test]
    fn scope_violations_skip_specs_and_allowlist() {
        let task = Task::parse(
            Path::new("specs/tasks/0001-a.md"),
            &VALID_READY
                .replace("scope: [src/a.rs]", "scope: [src/a.rs, src/task]"),
        )
        .unwrap();
        let changed: Vec<String> = [
            "src/a.rs",
            "src/task/state.rs",
            "specs/ctx.md",
            "specs/tasks/_index.md",
            "Cargo.lock",
            "src/b.rs",
            "README.md",
        ]
        .map(String::from)
        .to_vec();
        let allowed = ["Cargo.lock".to_string()];
        let diags = scope_violations(
            &task,
            Path::new(""),
            &changed,
            &allowed,
            Severity::Error,
            &[],
        );
        let flagged: Vec<String> =
            diags.iter().map(|d| d.file.display().to_string()).collect();
        assert_eq!(flagged, ["src/b.rs", "README.md"]);
        assert!(diags.iter().all(|d| d.code == "out-of-scope"));
        assert!(diags[0].message.contains("task scope 0001-a add src/b.rs"));
        assert!(
            !diags[0].message.contains("in scope of"),
            "no candidates: {}",
            diags[0].message
        );

        // A file another open task covers names that task.
        let other = Task::parse(
            Path::new("specs/tasks/0002-b.md"),
            &VALID_READY
                .replace("id: 0001-a", "id: 0002-b")
                .replace("scope: [src/a.rs]", "scope: [src/b.rs]")
                .replace("scope approved: src/a.rs", "scope approved: src/b.rs"),
        )
        .unwrap();
        let diags = scope_violations(
            &task,
            Path::new(""),
            &["src/b.rs".to_string()],
            &[],
            Severity::Error,
            &[&other],
        );
        assert!(
            diags[0].message.contains("in scope of `0002-b` (ready)"),
            "got {}",
            diags[0].message
        );

        let warned = scope_violations(
            &task,
            Path::new(""),
            &changed,
            &[],
            Severity::Warning,
            &[],
        );
        assert_eq!(warned.len(), 3, "Cargo.lock flagged without the allowlist");
        assert!(warned.iter().all(|d| d.severity == Severity::Warning));
    }

    #[test]
    fn done_tasks_belong_in_done_and_approval_needs_a_summary() {
        let to = |status: &str, extra_log: &str| {
            format!(
                "{VALID_READY}- 2026-10-03 advance ready → in-progress/implement\n- 2026-10-03 advance in-progress/implement → in-progress/verify\n- 2026-10-03 advance in-progress/verify → in-progress/review\n- 2026-10-03 advance in-progress/review → approval\n{extra_log}"
            )
            .replace("status: ready", status)
        };
        let approval = to("status: approval", "");
        let tmp = project(&[("0001-a.md", &approval)]);
        assert_eq!(codes(&tmp), [("summary-missing", W)]);

        let summarized =
            approval.replace("## Log", "## Summary\n\nShipped a.\n\n## Log");
        let tmp = project(&[("0001-a.md", &summarized)]);
        assert_eq!(codes(&tmp), []);

        let done = to("status: done", "- 2026-10-03 advance approval → done\n");
        let tmp = project(&[("0001-a.md", &done)]);
        assert_eq!(codes(&tmp), [("not-archived", E)]);
    }

    #[test]
    fn invalid_glob_in_scope_is_an_error() {
        let bad = VALID_READY
            .replace("scope: [src/a.rs]", "scope: [src/a.rs, \"src/[\"]")
            .replace("approved: src/a.rs", "approved: src/a.rs, src/[");
        let tmp = project(&[("0001-a.md", &bad)]);
        assert_eq!(codes(&tmp), [("scope-glob", E)]);
    }
}

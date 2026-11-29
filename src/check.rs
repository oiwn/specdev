//! `specdev check`: spec-level rules reported by `status`, plus quality,
//! track, and formatting diagnostics. Any error exits 1; warnings alone exit 0.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use specdev_api::task::{Status, Task};

use crate::Error;
use crate::config::Config;
use crate::diag::{Diagnostic, Severity};
use crate::fmt;
use crate::md;
use crate::output::{self, Format, Report};
use crate::quality;
use crate::scan;
use crate::scope;
use crate::status;
use crate::task;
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

    // One snapshot supplies the scope, ctx-reference, and stored-body rules.
    // A missing server or failing store skips only those rules.
    let mut diagnostics = match task::load_tasks() {
        Ok(tasks) => {
            let mut stored = scope_check(&tasks, &config, root, staged);
            stored.extend(ctx_task_refs(root, &tasks)?);
            stored.extend(stored_remark_diagnostics(&tasks));
            stored
        }
        Err(error) => vec![Diagnostic::warning(
            root.join("specs"),
            None,
            "store-unreachable",
            format!("stored-task checks skipped: {error}"),
        )],
    };
    diagnostics.extend(config.legacy.iter().map(|key| {
        Diagnostic::warning(
            root.join(crate::config::CONFIG_FILE),
            None,
            "config-legacy",
            format!(
                "`{key}` is no longer used (tasks live in the store); delete it"
            ),
        )
    }));
    diagnostics.extend(status::spec_diagnostics(root)?);
    diagnostics.extend(quality::spec_diagnostics(root, &config)?);
    diagnostics.extend(crate::track::diagnostics(root)?);
    diagnostics.extend(fmt::unformatted(root)?);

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

/// Changed files against the in-progress task, or against every task in
/// approval when none is in progress. The server permits only one in-progress
/// task per project. With no task in either position there is nothing to guard.
fn scope_check(
    tasks: &[Task],
    config: &Config,
    root: &Path,
    staged: bool,
) -> Vec<Diagnostic> {
    let in_progress: Vec<&Task> = tasks
        .iter()
        .filter(|task| task.status == Status::InProgress)
        .collect();
    let owners = if in_progress.is_empty() {
        tasks
            .iter()
            .filter(|task| task.status == Status::Approval)
            .collect::<Vec<_>>()
    } else {
        in_progress
    };
    let Some(first) = owners.first() else {
        return Vec::new();
    };
    match vcs::changed_files(root, staged) {
        vcs::Changes::Files(changed) => {
            let others: Vec<&Task> = tasks
                .iter()
                .filter(|task| {
                    task::is_open(task)
                        && !owners.iter().any(|owner| owner.id == task.id)
                })
                .collect();
            scope_violations(
                first,
                &owners,
                root,
                &changed,
                &config.scope.always_allowed,
                &others,
            )
        }
        vcs::Changes::Unavailable(reason) => vec![Diagnostic::warning(
            task_label(first),
            None,
            "scope-skipped",
            format!("scope check skipped: {reason}"),
        )],
    }
}

/// Paths no active owner covers, after removing every owner's baseline and the
/// paths specdev owns or the project always allows. A path covered by another
/// open task names that task so the change can be moved to its proper owner.
fn scope_violations(
    first: &Task,
    owners: &[&Task],
    root: &Path,
    changed: &[String],
    always_allowed: &[String],
    others: &[&Task],
) -> Vec<Diagnostic> {
    changed
        .iter()
        .filter(|path| {
            !owners.iter().any(|owner| owner.baseline.iter().any(|base| base == *path))
                && !scope::specdev_owned(path)
                && !always_allowed.iter().any(|entry| scope::covers(entry, path))
                && !owners
                    .iter()
                    .any(|owner| owner.scope.iter().any(|entry| scope::covers(entry, path)))
        })
        .map(|path| {
            let covered: Vec<String> = others
                .iter()
                .filter(|other| other.scope.iter().any(|entry| scope::covers(entry, path)))
                .map(|other| format!("`{}` ({})", other.id, other.status))
                .collect();
            let owner_note = if covered.is_empty() {
                String::new()
            } else {
                format!("; in scope of {}", covered.join(", "))
            };
            Diagnostic::warning(
                root.join(path),
                None,
                "out-of-scope",
                format!(
                    "changed but not in the scope of `{}`{owner_note}; if the task needs it: `specdev task scope {} add {path} --reason \"...\"`",
                    first.id, first.id
                ),
            )
        })
        .collect()
}

fn task_label(task: &Task) -> PathBuf {
    PathBuf::from(format!("task {}", task.id))
}

/// Open remarks in open stored bodies, using the synthetic task label rather
/// than a filesystem path. Resolved dialogue and closed tasks are not findings.
fn stored_remark_diagnostics(tasks: &[Task]) -> Vec<Diagnostic> {
    tasks
        .iter()
        .filter(|stored| task::is_open(stored))
        .flat_map(|stored| {
            scan::parse_remarks(&stored.body)
                .into_iter()
                .filter(|remark| !remark.resolved)
                .map(move |remark| {
                    Diagnostic::warning(
                        task_label(stored),
                        Some(remark.line),
                        "task-remark",
                        format!("open ^^^ remark: {}", remark.text),
                    )
                })
        })
        .collect()
}

/// `ctx.md` references to tasks that are missing or not in progress/approval.
fn ctx_task_refs(root: &Path, tasks: &[Task]) -> Result<Vec<Diagnostic>, Error> {
    let path = root.join("specs").join("ctx.md");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&path)?;
    Ok(ctx_task_ids(&content)
        .into_iter()
        .filter_map(|(line, id)| {
            let task = tasks.iter().find(|task| task.id == id);
            let message = match task {
                None => format!("references task `{id}`, which is missing from the store"),
                Some(task)
                    if !matches!(task.status, Status::InProgress | Status::Approval) =>
                {
                    format!(
                        "references task `{id}`, which is `{}`, not in progress or approval",
                        task.status
                    )
                }
                Some(_) => return None,
            };
            Some(Diagnostic::warning(
                &path,
                Some(line),
                "ctx-task-inactive",
                message,
            ))
        })
        .collect())
}

/// Match only an id immediately before or after the standalone word `task`,
/// ignoring surrounding Markdown punctuation. This covers `Active task: k7f3`,
/// `task k7f3`, and ``task `k7f3` `` without treating every bare id as a reference.
/// Code blocks are ignored, like the other Markdown scans.
fn ctx_task_ids(content: &str) -> Vec<(usize, String)> {
    let outline = md::outline(content);
    let mut found = Vec::new();
    for (index, line) in content.lines().enumerate() {
        let line_number = index + 1;
        if outline.is_in_code(line_number) {
            continue;
        }
        let tokens: Vec<&str> = line
            .split_whitespace()
            .map(|token| token.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()))
            .collect();
        let mut ids = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            if !token.eq_ignore_ascii_case("task") {
                continue;
            }
            let neighbours = [
                tokens.get(index + 1),
                index
                    .checked_sub(1)
                    .and_then(|previous| tokens.get(previous)),
            ];
            for neighbour in neighbours.into_iter().flatten() {
                if specdev_api::task::valid_task_id(neighbour)
                    && !ids.iter().any(|id| id == neighbour)
                {
                    ids.push(*neighbour);
                }
            }
        }
        found.extend(ids.into_iter().map(|id| (line_number, id.to_string())));
    }
    found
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

    fn stored_task(
        id: &str,
        status: &str,
        scope: &[&str],
        body: &str,
        baseline: &[&str],
    ) -> Task {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "project": "p",
            "title": format!("Task {id}"),
            "kind": "feature",
            "status": status,
            "stage": if status == "in-progress" { Some("implement") } else { None },
            "priority": "p2",
            "risk": "safe",
            "labels": [],
            "scope": scope,
            "body": body,
            "goal": "",
            "plan": "",
            "acceptance": "",
            "review": "",
            "approved_scope": [],
            "baseline": baseline,
            "created": 1,
            "updated": 2,
            "version": 3,
        }))
        .unwrap()
    }

    #[test]
    fn scope_matching_skips_baselines_specs_and_allowlisted_paths() {
        let active = stored_task(
            "k7f3",
            "in-progress",
            &["src/owned.rs"],
            "",
            &["src/prior.rs"],
        );
        let other = stored_task("a2b3", "draft", &["src/other.rs"], "", &[]);
        let changed = [
            "src/owned.rs",
            "src/prior.rs",
            "specs/ctx.md",
            "Cargo.lock",
            "src/stray.rs",
            "src/other.rs",
        ]
        .map(String::from);
        let diagnostics = scope_violations(
            &active,
            &[&active],
            Path::new(""),
            &changed,
            &["Cargo.lock".into()],
            &[&other],
        );
        let files: Vec<String> = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.file.display().to_string())
            .collect();
        assert_eq!(files, ["src/stray.rs", "src/other.rs"]);
        assert!(diagnostics.iter().all(|d| d.severity == Severity::Warning));
        assert!(
            diagnostics[1]
                .message
                .contains("in scope of `a2b3` (draft)")
        );
        assert!(
            diagnostics[0]
                .message
                .contains("task scope k7f3 add src/stray.rs")
        );
    }

    #[test]
    fn stored_remark_warnings_cover_open_bodies_only() {
        let body = "\
## Plan

^^^ open question

^^^ answered question
&&& yes

```
^^^ code example
```
";
        let tasks = [
            stored_task("k7f3", "draft", &[], body, &[]),
            stored_task("a2b3", "blocked", &[], "^^^ blocked question\n", &[]),
            stored_task("m2q7", "done", &[], "^^^ closed question\n", &[]),
        ];
        let diagnostics = stored_remark_diagnostics(&tasks);
        let labels: Vec<String> = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.file.display().to_string())
            .collect();
        assert_eq!(labels, ["task k7f3", "task a2b3"]);
        assert_eq!(diagnostics[0].line, Some(3));
        assert_eq!(diagnostics[1].line, Some(1));
        assert!(diagnostics.iter().all(|d| d.code == "task-remark"));
        assert!(
            diagnostics[0]
                .message
                .contains("open ^^^ remark: open question")
        );
    }

    #[test]
    fn ctx_ids_require_the_word_task_beside_a_valid_id() {
        let content = "\
# Current Task Context
Active task: k7f3
task a2b3
Task: `m2q7`
`c4d5` task
subtask abcd
bare abcd
```
task d4e5
```
";
        assert_eq!(
            ctx_task_ids(content),
            [
                (2, "k7f3".into()),
                (3, "a2b3".into()),
                (4, "m2q7".into()),
                (5, "c4d5".into()),
            ]
        );
    }

    #[test]
    fn ctx_refs_warn_for_missing_done_and_ready_tasks_only() {
        let tmp = TempDir::new().unwrap();
        fs::create_dir(tmp.path().join("specs")).unwrap();
        fs::write(
            tmp.path().join("specs/ctx.md"),
            "# Current Task Context\n\
             Active task: k7f3\n\
             task a2b3\n\
             task m2q7\n\
             task c4d5\n",
        )
        .unwrap();
        let tasks = [
            stored_task("k7f3", "in-progress", &[], "", &[]),
            stored_task("a2b3", "done", &[], "", &[]),
            stored_task("m2q7", "ready", &[], "", &[]),
        ];
        let diagnostics = ctx_task_refs(tmp.path(), &tasks).unwrap();
        let lines: Vec<Option<usize>> = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.line)
            .collect();
        assert_eq!(lines, [Some(3), Some(4), Some(5)]);
        assert!(diagnostics.iter().all(|d| d.code == "ctx-task-inactive"));
        assert!(diagnostics[0].message.contains("`done`"));
        assert!(diagnostics[1].message.contains("`ready`"));
        assert!(diagnostics[2].message.contains("missing"));
    }
}

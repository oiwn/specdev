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
    task: Option<&str>,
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
            let mut stored = match task {
                Some(id) => named_scope_check(&tasks, id, &config, root, staged)?,
                None => scope_check(&tasks, &config, root, staged),
            };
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

/// Changed files against the tasks that own them: every task in progress or,
/// when none is, every task in approval. Several tasks can be in progress at
/// once; a path is fine when it is in the scope of any one of them, and a
/// path in none is reported against all of them. With no task in either
/// position there is nothing to guard.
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
            .collect()
    } else {
        in_progress
    };
    guard(owners, tasks, config, root, staged)
}

/// `check --task <id>`: the same rule with the named task (id or slug) as
/// the only owner, whatever its status.
fn named_scope_check(
    tasks: &[Task],
    id: &str,
    config: &Config,
    root: &Path,
    staged: bool,
) -> Result<Vec<Diagnostic>, Error> {
    let owner = owner(tasks, id)?;
    Ok(guard(vec![owner], tasks, config, root, staged))
}

/// The task `id` (a short id or a slug) names.
fn owner<'a>(tasks: &'a [Task], id: &str) -> Result<&'a Task, Error> {
    tasks
        .iter()
        .find(|task| task.id == id || task.slug.as_deref() == Some(id))
        .ok_or_else(|| {
            Error::Usage(format!(
                "no task `{id}` in the store; --task takes a task id or slug"
            ))
        })
}

/// Report each changed path that no owner accounts for: its baseline, its
/// scope, a path specdev owns, or one the project always allows.
fn guard(
    owners: Vec<&Task>,
    tasks: &[Task],
    config: &Config,
    root: &Path,
    staged: bool,
) -> Vec<Diagnostic> {
    if owners.is_empty() {
        return Vec::new();
    }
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
                &owners,
                root,
                &changed,
                &config.scope.always_allowed,
                &others,
            )
        }
        vcs::Changes::Unavailable(reason) => vec![Diagnostic::warning(
            tasks_label(&owners),
            None,
            "scope-skipped",
            format!("scope check skipped: {reason}"),
        )],
    }
}

/// A path no owner covers. A path another open task covers names that task
/// so the change can be moved to its proper owner; with several owners the
/// message lists them all, since any of them could take the path.
fn scope_violations(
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
            let [owner] = owners else {
                let listed = owners
                    .iter()
                    .map(|owner| format!("`{}`", owner.id))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Diagnostic::warning(
                    root.join(path),
                    None,
                    "out-of-scope",
                    format!(
                        "changed but not in the scope of any active task ({listed}){owner_note}; if one of them needs it: `specdev task scope <id> add {path} --reason \"...\"`"
                    ),
                );
            };
            Diagnostic::warning(
                root.join(path),
                None,
                "out-of-scope",
                format!(
                    "changed but not in the scope of `{}`{owner_note}; if the task needs it: `specdev task scope {} add {path} --reason \"...\"`",
                    owner.id, owner.id
                ),
            )
        })
        .collect()
}

/// The label of a diagnostic about one stored task.
fn task_label(task: &Task) -> PathBuf {
    PathBuf::from(format!("task {}", task.id))
}

/// The label of a diagnostic about several stored tasks.
fn tasks_label(tasks: &[&Task]) -> PathBuf {
    let ids = tasks
        .iter()
        .map(|task| task.id.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    PathBuf::from(format!("task {ids}"))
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
        assert_eq!(
            diagnostics[0].message,
            "changed but not in the scope of `k7f3`; if the task needs it: `specdev task scope k7f3 add src/stray.rs --reason \"...\"`"
        );
    }

    /// Two tasks in progress: a path in either scope is fine, and a path in
    /// neither is reported against both, not just the first.
    #[test]
    fn several_tasks_in_progress_own_their_paths_together() {
        let first = stored_task("a100", "in-progress", &["src/search.rs"], "", &[]);
        let second = stored_task(
            "b200",
            "in-progress",
            &["src/footer.rs", "docs/ui"],
            "",
            &[],
        );
        let other = stored_task("c300", "ready", &["docs/new.md"], "", &[]);
        let changed = [
            "src/search.rs",
            "src/footer.rs",
            "docs/ui/x.md",
            "src/stray.rs",
            "docs/new.md",
        ]
        .map(String::from);
        let diagnostics = scope_violations(
            &[&first, &second],
            Path::new(""),
            &changed,
            &[],
            &[&other],
        );
        let files: Vec<String> = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.file.display().to_string())
            .collect();
        assert_eq!(files, ["src/stray.rs", "docs/new.md"]);
        assert_eq!(
            diagnostics[0].message,
            "changed but not in the scope of any active task (`a100`, `b200`); if one of them needs it: `specdev task scope <id> add src/stray.rs --reason \"...\"`"
        );
        assert!(
            diagnostics[1]
                .message
                .contains("; in scope of `c300` (ready); "),
            "{}",
            diagnostics[1].message
        );
        assert_eq!(
            tasks_label(&[&first, &second]).display().to_string(),
            "task a100, b200"
        );
    }

    /// `--task` guards with that task alone, whatever its status, and a task
    /// that isn't there is a usage error rather than a silent pass.
    #[test]
    fn a_named_task_is_the_only_owner() {
        let active = stored_task("a100", "in-progress", &["src/owned.rs"], "", &[]);
        let mut ready = stored_task("b200", "ready", &["src/ready.rs"], "", &[]);
        ready.slug = Some("ship-ready".into());
        let tasks = [active, ready];

        // The in-progress task's own scope doesn't count for another task.
        let changed = ["src/owned.rs", "src/ready.rs"].map(String::from);
        let diagnostics = scope_violations(
            &[&tasks[1]],
            Path::new(""),
            &changed,
            &[],
            &[&tasks[0]],
        );
        let files: Vec<String> = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.file.display().to_string())
            .collect();
        assert_eq!(files, ["src/owned.rs"]);
        assert!(
            diagnostics[0]
                .message
                .contains("in scope of `a100` (in-progress)"),
            "{}",
            diagnostics[0].message
        );

        // Both the id and the slug name the task.
        assert_eq!(owner(&tasks, "b200").unwrap().id, "b200");
        assert_eq!(owner(&tasks, "ship-ready").unwrap().id, "b200");
        let error = owner(&tasks, "zz99").unwrap_err().to_string();
        assert_eq!(
            error,
            "no task `zz99` in the store; --task takes a task id or slug"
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

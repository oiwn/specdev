//! `task drop`: close tasks that won't be done (superseded, duplicate, out of
//! date), for one task or a batch. Each task logs `dropped: <reason>` and
//! moves to `specs/tasks/done/` with status `dropped`. Nothing shipped, so
//! there is no CHANGELOG entry and no gate beyond the safety net.
//!
//! Every task is checked before anything is written, so one bad id stops the
//! whole batch.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::Error;
use crate::output::{self, Format, Report};

use super::done::archive;
use super::state::{self, StateReport, usage};
use super::transition;
use super::{LogEvent, Status, Task};

/// A task that may be dropped, with its new state already applied.
struct Dropping {
    task: Task,
    old_path: PathBuf,
    report: StateReport,
}

pub fn drop(
    root: &Path,
    queries: &[String],
    reason: &str,
    dry_run: bool,
    format: Format,
) -> Result<(), Error> {
    let reason = state::one_line("--reason", reason)?;
    let mut dropping: Vec<Dropping> = Vec::new();
    let mut blockers = Vec::new();
    for query in queries {
        match prepare(root, query, reason) {
            Ok(d)
                if dropping.iter().any(|o| o.task.front.id == d.task.front.id) =>
            {
                blockers.push(format!("`{}` is listed twice", d.task.front.id));
            }
            Ok(d) => dropping.push(d),
            Err(e) => blockers.push(e.to_string()),
        }
    }
    if !blockers.is_empty() {
        let what = if queries.len() > 1 {
            "nothing dropped; fix these first:\n"
        } else {
            ""
        };
        return Err(usage(format!("{what}{}", blockers.join("\n"))));
    }

    let index = if dry_run {
        None
    } else {
        let moved = dropping.iter().map(|d| (&d.task, d.old_path.as_path()));
        Some(archive(root, moved)?.display().to_string())
    };
    output::emit(
        &DropReport {
            dry_run,
            dropped: dropping.into_iter().map(|d| d.report).collect(),
            index,
        },
        format,
    )
}

/// Load one task and apply the drop on a copy; nothing is written.
fn prepare(root: &Path, query: &str, reason: &str) -> Result<Dropping, Error> {
    let loaded = state::load(root, query)?;
    let id = loaded.task.front.id.clone();
    let from = loaded.task.position();
    if !transition::can_drop(from.status) {
        return Err(usage(format!("`{id}` is `{from}`; it can't be dropped")));
    }
    let mut task = loaded.task.clone();
    task.front.status = Status::Dropped;
    task.front.stage = None;
    task.front.blocked_reason = None;
    let log = state::append(
        &mut task,
        vec![LogEvent::Dropped {
            reason: reason.to_string(),
        }],
    );
    let old_path = task.path.clone();
    task.path = loaded
        .store
        .done_dir()
        .join(old_path.file_name().unwrap_or_default());
    if task.path.exists() {
        return Err(usage(format!("{} already exists", task.path.display())));
    }
    state::refuse_new_errors(&loaded, &task, root)?;
    let report = StateReport {
        id,
        from: from.to_string(),
        to: task.position().to_string(),
        via: Vec::new(),
        log,
        note: Some(task.path.display().to_string()),
        index: String::new(),
    };
    Ok(Dropping {
        task,
        old_path,
        report,
    })
}

#[derive(Serialize)]
struct DropReport {
    dry_run: bool,
    dropped: Vec<StateReport>,
    index: Option<String>,
}

impl Report for DropReport {
    fn text(&self) -> String {
        let mut out = Vec::new();
        if self.dry_run {
            out.push("Dry run: nothing written. Would drop:".to_string());
        }
        // One line per task (the note is where it moves to).
        for r in &self.dropped {
            let moved = r.note.as_deref().unwrap_or_default();
            out.push(format!("{} — {} → {} ({moved})", r.id, r.from, r.to));
        }
        out.join("\n")
    }
}

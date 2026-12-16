//! The task → files graph. The server can't see the repository, so the CLI
//! resolves each task's scope to concrete files and replaces the task's set
//! in the store (`POST /tasks/{id}/files`) before anything reads the graph:
//! a start's overlap check, `task conflicts`, and `task next`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;
use serde_json::Value;
use specdev_api::routes;
use specdev_api::task::{
    Conflict, FilesReply, FilesRequest, MAX_FILES, Task, TaskList, valid_files,
};

use crate::Error;
use crate::output::{self, Format, Report};
use crate::service::Client;
use crate::vcs::{self, Changes};

use super::pipeline::StoreClient;
use super::query_value;

/// The repository's files, listed once so that several tasks resolve
/// against the same list.
pub(crate) struct Repo {
    listed: Result<Vec<String>, String>,
}

impl Repo {
    pub(crate) fn list(root: &Path) -> Self {
        let listed = match vcs::repo_files(root) {
            Changes::Files(files) => Ok(files),
            Changes::Unavailable(reason) => Err(reason),
        };
        Self { listed }
    }

    /// The files `task` plans to change right now: what its scope covers in
    /// the repository, plus the plain entries that match nothing. An empty
    /// scope plans no files whatever the repository holds.
    fn resolve(&self, task: &Task) -> Result<Vec<String>, SyncError> {
        if task.scope.is_empty() {
            return Ok(Vec::new());
        }
        let repo = self
            .listed
            .as_ref()
            .map_err(|reason| SyncError::NoRepo(reason.clone()))?;
        let files = crate::scope::files(&task.scope, repo);
        if valid_files(&files) {
            Ok(files)
        } else {
            Err(SyncError::Unresolved(format!(
                "its scope covers {} files; the store keeps at most {MAX_FILES}",
                files.len()
            )))
        }
    }
}

/// Why a task's files stayed as the store had them.
#[derive(Debug)]
pub(crate) enum SyncError {
    /// The repository can't be listed from here, so no task's files can be
    /// resolved: not inside a git work tree.
    NoRepo(String),
    /// This task's scope can't be sent: it covers more files than the
    /// store keeps.
    Unresolved(String),
    /// The server refused the new set.
    Refused(String),
}

impl SyncError {
    /// The line a command prints as a warning when a sync fails. A missing
    /// repository is one problem for every task, so it names none.
    pub(crate) fn warning(&self, id: &str) -> String {
        match self {
            Self::NoRepo(reason) => format!("task files not synced: {reason}"),
            Self::Unresolved(reason) | Self::Refused(reason) => {
                format!("files of `{id}` not synced: {reason}")
            }
        }
    }
}

/// Replace the task's files in the store with the ones its scope resolves
/// to now.
pub(crate) fn sync<C: StoreClient + ?Sized>(
    client: &C,
    repo: &Repo,
    task: &Task,
) -> Result<FilesReply, SyncError> {
    let files = repo.resolve(task)?;
    client
        .post(
            &routes::TASK_FILES.replace("{id}", &task.id),
            &FilesRequest { files },
        )
        .map_err(SyncError::Refused)
}

/// Sync one task's files from the project the command runs in. Returns the
/// warning to print when that failed; a later sync point (the start,
/// `conflicts`, `next`) tries again.
pub(crate) fn sync_at<C: StoreClient + ?Sized>(
    client: &C,
    task: &Task,
) -> Option<String> {
    let warning = |reason: String| {
        Some(format!("files of `{}` not synced: {reason}", task.id))
    };
    let root = crate::trust::project_root().map_err(|error| error.to_string());
    let root = match root {
        Ok(root) => root,
        Err(reason) => return warning(reason),
    };
    sync(client, &Repo::list(&root), task)
        .err()
        .map(|error| error.warning(&task.id))
}

/// Sync the files of every open task. A failed sync is a warning: the task
/// keeps the set the store already holds, which is read back so callers
/// still see it. Returns the stored set per task id, less the tasks whose
/// set could neither be written nor read.
pub(crate) fn sync_open<C: StoreClient + ?Sized>(
    client: &C,
    repo: &Repo,
    tasks: &[Task],
) -> BTreeMap<String, Vec<String>> {
    let mut stored = BTreeMap::new();
    let mut missing_repo = false;
    for task in tasks.iter().filter(|task| super::is_open(task)) {
        let files = match sync(client, repo, task) {
            Ok(reply) => reply.files,
            Err(error) => {
                // A repository that can't be listed is one warning, however
                // many tasks there are.
                match &error {
                    SyncError::NoRepo(_) if missing_repo => {}
                    _ => super::warn(&error.warning(&task.id)),
                }
                missing_repo |= matches!(error, SyncError::NoRepo(_));
                let Ok(reply) = client.get::<FilesReply>(
                    &routes::TASK_FILES.replace("{id}", &task.id),
                ) else {
                    continue;
                };
                reply.files
            }
        };
        stored.insert(task.id.clone(), files);
    }
    stored
}

/// `task conflicts [<id>]`: sync every open task, then print the pairs of
/// open tasks that share a file, all of them or only those including `id`.
pub(super) fn conflicts(
    client: &Client,
    id: Option<&str>,
    format: Format,
) -> Result<(), Error> {
    let list: TaskList = client.get(routes::TASKS)?;
    let root = crate::trust::project_root()?;
    sync_open(client, &Repo::list(&root), &list.tasks);
    let mut path = String::from(routes::TASK_CONFLICTS);
    if let Some(id) = id {
        path.push_str("?task=");
        path.push_str(&query_value(id));
    }
    let reply: Value = client.get(&path)?;
    output::emit(&ConflictsReport::new(reply)?, format)
}

/// `conflicts`: one line per pair, or `no conflicts`.
#[derive(Serialize)]
struct ConflictsReport {
    #[serde(flatten)]
    reply: Value,
    #[serde(skip)]
    conflicts: Vec<Conflict>,
}

impl ConflictsReport {
    fn new(reply: Value) -> Result<Self, Error> {
        let conflicts = super::decode::<specdev_api::task::ConflictsReply>(&reply)?;
        Ok(Self {
            reply,
            conflicts: conflicts.conflicts,
        })
    }
}

impl Report for ConflictsReport {
    fn text(&self) -> String {
        if self.conflicts.is_empty() {
            return "no conflicts".into();
        }
        self.conflicts
            .iter()
            .map(|conflict| {
                format!(
                    "{} ↔ {}: {}",
                    conflict.a,
                    conflict.b,
                    conflict.paths.join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_warnings_name_the_task_and_the_reason() {
        let no_repo = SyncError::NoRepo("not inside a git work tree".into());
        assert_eq!(
            no_repo.warning("k7f3"),
            "task files not synced: not inside a git work tree",
            "a missing repository is one problem for every task"
        );
        let unresolved = SyncError::Unresolved(
            "its scope covers 12000 files; the store keeps at most 10000".into(),
        );
        assert_eq!(
            unresolved.warning("k7f3"),
            "files of `k7f3` not synced: its scope covers 12000 files; the store keeps at most 10000"
        );
        let refused =
            SyncError::Refused("specdev-server: store is down (store)".into());
        assert_eq!(
            refused.warning("k7f3"),
            "files of `k7f3` not synced: specdev-server: store is down (store)"
        );
    }

    #[test]
    fn conflict_lines_name_both_tasks_and_every_shared_file() {
        use serde_json::json;

        let reply = json!({"conflicts": [
            {"a": "a2b3", "b": "k7f3", "paths": ["src/lib.rs", "src/main.rs"]}
        ]});
        let report = ConflictsReport::new(reply.clone()).unwrap();
        assert_eq!(report.text(), "a2b3 ↔ k7f3: src/lib.rs, src/main.rs");
        assert_eq!(serde_json::to_value(&report).unwrap(), reply);
        assert_eq!(
            ConflictsReport::new(json!({"conflicts": []}))
                .unwrap()
                .text(),
            "no conflicts"
        );
    }
}

//! The file list: specs, open tasks with their status, tracks, cached stored
//! tasks, and the read-only archive. Markdown is rebuilt whenever a directory
//! changes; stored tasks come from the local snapshot and refresh separately.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use specdev_api::task::Task;

use crate::issue::cache::{Cache, TaskClient};
use crate::task::TaskStore;
use crate::track;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    /// File name without `.md`.
    pub label: String,
    pub group: Group,
    /// `in-progress/verify` style, for open tasks.
    pub status: Option<String>,
    pub read_only: bool,
}

/// Browser groups, declared in display order: what's being worked on first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Tracks,
    Tasks,
    Issues,
    /// Header-only spelling for a stale snapshot; rows stay in `Issues`.
    IssuesStale,
    Specs,
    Done,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Specs => "specs",
            Self::Tasks => "tasks",
            Self::Issues => "issues",
            Self::IssuesStale => "issues (stale)",
            Self::Tracks => "tracks",
            Self::Done => "done",
        }
    }
}

/// The list plus the directory stamps it was built from.
#[derive(Debug, Clone)]
pub struct Browser {
    pub entries: Vec<Entry>,
    stamps: Vec<(PathBuf, (u128, u64))>,
    /// `None` only for synthetic browsers in component tests.
    issues: Option<Arc<Cache>>,
}

/// One row of the browser pane: a group header or a file.
#[derive(Debug, Clone)]
pub struct FlatItem {
    pub group: Group,
    pub entry: Option<Entry>,
}

impl Browser {
    /// Assemble from entries without directory stamps (tests).
    #[cfg(test)]
    pub fn with_entries(entries: Vec<Entry>) -> Self {
        Self {
            entries,
            stamps: Vec::new(),
            issues: None,
        }
    }

    /// Rows in display order: a group header, then its files. With
    /// `show_done` off the archive is folded to its header alone.
    pub fn flat(&self, show_done: bool) -> Vec<FlatItem> {
        let mut out = Vec::new();
        let mut last: Option<Group> = None;
        let issues_stale = self.issues.as_ref().is_some_and(|cache| cache.stale);
        for entry in &self.entries {
            if last != Some(entry.group) {
                let group = if entry.group == Group::Issues && issues_stale {
                    Group::IssuesStale
                } else {
                    entry.group
                };
                out.push(FlatItem { group, entry: None });
                last = Some(entry.group);
            }
            if entry.group == Group::Done && !show_done {
                continue;
            }
            out.push(FlatItem {
                group: entry.group,
                entry: Some(entry.clone()),
            });
        }
        out
    }

    pub fn load(root: &Path) -> Self {
        let project = crate::calllog::project(root);
        Self::with_cache(root, Cache::load(project))
    }

    /// A browser around a particular snapshot (the TUI tests use a temp one).
    pub(crate) fn with_cache(root: &Path, issues: Cache) -> Self {
        let mut browser = Self {
            entries: Vec::new(),
            stamps: Vec::new(),
            issues: Some(Arc::new(issues)),
        };
        browser.reload_files(root);
        browser
    }

    /// Re-read only the Markdown groups, keeping the stored-task snapshot and
    /// its freshness marker across ordinary directory reloads.
    pub(crate) fn reload_files(&mut self, root: &Path) {
        let mut entries = Vec::new();
        let specs = root.join("specs");
        let mut stamp_dirs = vec![
            specs.clone(),
            root.join(crate::task::TASKS_DIR),
            root.join(track::TRACKS_DIR),
            root.join(crate::task::TASKS_DIR).join("done"),
        ];
        if let Ok(files) = crate::fmt::markdown_files(&specs) {
            for path in files {
                entries.push(entry(&path, Group::Specs, None));
            }
        }
        if let Ok(store) = TaskStore::open(root) {
            for task in store.queue() {
                entries.push(entry(
                    &task.path,
                    Group::Tasks,
                    Some(task.position()),
                ));
            }
            for task in &store.done {
                entries.push(entry(&task.path, Group::Done, Some(task.position())));
            }
        }
        if let Ok(files) = track::files(root) {
            for path in files {
                entries.push(entry(&path, Group::Tracks, None));
            }
        }
        entries.extend(self.issue_entries());
        // Stable: files keep their order inside each group.
        entries.sort_by_key(|e| e.group);
        self.entries = entries;
        self.stamps = stamp_dirs
            .drain(..)
            .filter_map(|d| fs::metadata(&d).ok().map(|m| (d, dir_stamp(&m))))
            .collect();
    }

    /// Refresh stored tasks without surfacing a dialog: a failed request leaves
    /// the rows in place and the cache marks the group stale.
    pub(crate) fn refresh_issues(&mut self, client: &(impl TaskClient + ?Sized)) {
        if let Some(cache) = &mut self.issues {
            let _ = Arc::make_mut(cache).refresh(client);
        }
        self.entries.retain(|entry| entry.group != Group::Issues);
        self.entries.extend(self.issue_entries());
        self.entries.sort_by_key(|entry| entry.group);
    }

    pub(crate) fn mark_issues_stale(&mut self) {
        if let Some(cache) = &mut self.issues {
            Arc::make_mut(cache).stale = true;
        }
    }

    /// The stored task behind a synthetic `issue:<id>` selection.
    pub(crate) fn issue(&self, path: &Path) -> Option<&Task> {
        let id = path.to_str()?.strip_prefix(ISSUE_KEY_PREFIX)?;
        self.issues
            .as_ref()?
            .tasks
            .iter()
            .find(|task| task.id == id)
    }

    fn issue_entries(&self) -> Vec<Entry> {
        self.issues
            .as_ref()
            .map(|cache| {
                cache
                    .tasks
                    .iter()
                    .map(|task| Entry {
                        path: issue_path(&task.id),
                        label: format!("{} {}", task.id, task.title),
                        group: Group::Issues,
                        status: Some(match task.stage {
                            Some(stage) => format!("{}/{}", task.status, stage),
                            None => task.status.to_string(),
                        }),
                        read_only: true,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// True when any watched directory changed since this list was built.
    pub fn stale(&self) -> bool {
        self.stamps.iter().any(|(dir, stamp)| {
            fs::metadata(dir)
                .map(|m| dir_stamp(&m) != *stamp)
                .unwrap_or(true)
        })
    }
}

pub(crate) const ISSUE_KEY_PREFIX: &str = "issue:";

pub(crate) fn issue_path(id: &str) -> PathBuf {
    PathBuf::from(format!("{ISSUE_KEY_PREFIX}{id}"))
}

fn entry(
    path: &Path,
    group: Group,
    position: Option<crate::task::Position>,
) -> Entry {
    let label = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let status = position.map(|p| p.to_string());
    let read_only = matches!(group, Group::Done | Group::Issues);
    Entry {
        path: path.to_path_buf(),
        label,
        group,
        status,
        read_only,
    }
}

fn dir_stamp(meta: &fs::Metadata) -> (u128, u64) {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    (mtime, meta.len())
}

#[cfg(test)]
mod tests {}

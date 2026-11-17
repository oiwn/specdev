//! The file list: specs, open tasks with their status, tracks, and the
//! read-only archive — rebuilt whenever a directory changes, so files an
//! agent creates or archives show up without a restart.

use std::fs;
use std::path::{Path, PathBuf};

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
    Specs,
    Done,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Specs => "specs",
            Self::Tasks => "tasks",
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
        }
    }

    /// Rows in display order: a group header, then its files. With
    /// `show_done` off the archive is folded to its header alone.
    pub fn flat(&self, show_done: bool) -> Vec<FlatItem> {
        let mut out = Vec::new();
        let mut last: Option<Group> = None;
        for entry in &self.entries {
            if last != Some(entry.group) {
                out.push(FlatItem {
                    group: entry.group,
                    entry: None,
                });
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
        // Stable: files keep their order inside each group.
        entries.sort_by_key(|e| e.group);
        let stamps = stamp_dirs
            .drain(..)
            .filter_map(|d| fs::metadata(&d).ok().map(|m| (d, dir_stamp(&m))))
            .collect();
        Self { entries, stamps }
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
    let read_only = group == Group::Done;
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

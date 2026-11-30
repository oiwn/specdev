//! The file list: specs, tracks, and cached stored tasks. Markdown is rebuilt
//! whenever a directory changes; stored tasks refresh separately.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use specdev_api::task::{Status, Task};

use crate::task::cache::{Cache, TaskClient};
use crate::track;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    /// File name without `.md`, or the specs-relative path without `.md` for a
    /// nested spec, or the stored task's slug.
    pub label: String,
    /// Stored task id, shown separately so it can line up the slugs.
    pub task_id: Option<String>,
    pub group: Group,
    /// `in-progress/verify` style, for stored tasks.
    pub status: Option<String>,
    pub read_only: bool,
}

/// Browser groups, declared in display order: what's being worked on first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Tracks,
    Tasks,
    /// Header-only spelling for a stale snapshot; rows stay in `Tasks`.
    TasksStale,
    Specs,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Specs => "specs",
            Self::Tasks => "tasks",
            Self::TasksStale => "tasks (stale)",
            Self::Tracks => "tracks",
        }
    }
}

/// The list plus the directory stamps it was built from.
#[derive(Debug, Clone)]
pub struct Browser {
    pub entries: Vec<Entry>,
    stamps: Vec<(PathBuf, (u128, u64))>,
    /// `None` only for synthetic browsers in component tests.
    tasks: Option<Arc<Cache>>,
}

/// A non-selectable heading between task rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heading {
    Group,
    Done,
}

/// One row of the browser pane: a heading or a file.
#[derive(Debug, Clone)]
pub struct FlatItem {
    pub group: Group,
    pub heading: Option<Heading>,
    pub entry: Option<Entry>,
}

impl Browser {
    /// Assemble from entries without directory stamps (tests).
    #[cfg(test)]
    pub fn with_entries(entries: Vec<Entry>) -> Self {
        Self {
            entries,
            stamps: Vec::new(),
            tasks: None,
        }
    }

    /// Rows in display order: group headings, files, and the done subheading.
    pub fn flat(&self) -> Vec<FlatItem> {
        let mut out = Vec::new();
        let mut last: Option<Group> = None;
        let mut done = false;
        let tasks_stale = self.tasks.as_ref().is_some_and(|cache| cache.stale);
        for entry in &self.entries {
            if last != Some(entry.group) {
                let group = if entry.group == Group::Tasks && tasks_stale {
                    Group::TasksStale
                } else {
                    entry.group
                };
                out.push(FlatItem {
                    group,
                    heading: Some(Heading::Group),
                    entry: None,
                });
                last = Some(entry.group);
                done = false;
            }
            if entry.group == Group::Tasks
                && finished(entry.status.as_deref())
                && !done
            {
                out.push(FlatItem {
                    group: Group::Tasks,
                    heading: Some(Heading::Done),
                    entry: None,
                });
                done = true;
            }
            out.push(FlatItem {
                group: entry.group,
                heading: None,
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
    pub(crate) fn with_cache(root: &Path, tasks: Cache) -> Self {
        let mut browser = Self {
            entries: Vec::new(),
            stamps: Vec::new(),
            tasks: Some(Arc::new(tasks)),
        };
        browser.reload_files(root);
        browser
    }

    /// Re-read only the Markdown groups, keeping the stored-task snapshot and
    /// its freshness marker across ordinary directory reloads.
    pub(crate) fn reload_files(&mut self, root: &Path) {
        let mut entries = Vec::new();
        let specs = root.join("specs");
        let mut stamp_dirs = vec![root.join(track::TRACKS_DIR)];
        if let Ok(listing) = crate::fmt::markdown_listing(&specs) {
            stamp_dirs.extend(listing.directories);
            for path in listing.files {
                entries.push(spec_entry(&path, &specs));
            }
        } else {
            stamp_dirs.push(specs);
        }
        if let Ok(files) = track::files(root) {
            for path in files {
                entries.push(entry(&path, Group::Tracks));
            }
        }
        entries.extend(self.task_entries());
        // Stable: files keep their order inside each group.
        entries.sort_by_key(|e| e.group);
        self.entries = entries;
        self.stamps = stamp_dirs
            .into_iter()
            .filter_map(|d| fs::metadata(&d).ok().map(|m| (d, dir_stamp(&m))))
            .collect();
    }

    /// Refresh stored tasks without surfacing a dialog: a failed request leaves
    /// the rows in place and the cache marks the group stale.
    pub(crate) fn refresh_tasks(&mut self, client: &(impl TaskClient + ?Sized)) {
        if let Some(cache) = &mut self.tasks {
            let _ = Arc::make_mut(cache).refresh(client);
        }
        self.entries.retain(|entry| entry.group != Group::Tasks);
        self.entries.extend(self.task_entries());
        self.entries.sort_by_key(|entry| entry.group);
    }

    /// The snapshot the background worker should own and refresh.
    pub(crate) fn cache(&self) -> Option<&Cache> {
        self.tasks.as_deref()
    }

    pub(crate) fn tasks_stale(&self) -> bool {
        self.tasks.as_ref().is_some_and(|cache| cache.stale)
    }

    /// Adopt a snapshot produced by the worker, keeping Markdown rows and the
    /// files cursor intact.
    pub(crate) fn replace_cache(&mut self, cache: Cache) {
        self.tasks = Some(Arc::new(cache));
        self.entries.retain(|entry| entry.group != Group::Tasks);
        self.entries.extend(self.task_entries());
        self.entries.sort_by_key(|entry| entry.group);
    }

    /// The stored task behind a synthetic `task:<id>` selection.
    pub(crate) fn task(&self, path: &Path) -> Option<&Task> {
        let id = path.to_str()?.strip_prefix(TASK_KEY_PREFIX)?;
        self.tasks.as_ref()?.tasks.iter().find(|task| task.id == id)
    }

    fn task_entries(&self) -> Vec<Entry> {
        self.tasks
            .as_ref()
            .map(|cache| {
                let mut tasks: Vec<_> = cache.tasks.iter().collect();
                tasks.sort_by(|left, right| {
                    task_rank(left)
                        .cmp(&task_rank(right))
                        .then_with(|| right.updated.cmp(&left.updated))
                        .then_with(|| left.id.cmp(&right.id))
                });
                tasks
                    .into_iter()
                    .map(|task| Entry {
                        path: task_path(&task.id),
                        label: task.slug.clone().unwrap_or_default(),
                        task_id: Some(task.id.clone()),
                        group: Group::Tasks,
                        status: Some(match task.stage {
                            Some(stage) => format!("{}/{}", task.status, stage),
                            None => task.status.to_string(),
                        }),
                        read_only: false,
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

/// The compact task name shown in the header.
pub(crate) fn task_name(task: &Task) -> &str {
    task.slug.as_deref().unwrap_or(&task.id)
}

fn task_rank(task: &Task) -> u8 {
    match task.status {
        Status::InProgress => 0,
        Status::Approval => 1,
        Status::Ready => 2,
        Status::Blocked => 3,
        Status::Draft => 4,
        Status::Done | Status::Dropped => 5,
    }
}

fn finished(status: Option<&str>) -> bool {
    status
        .and_then(|status| status.split('/').next())
        .and_then(|status| status.parse().ok())
        .is_some_and(|status| matches!(status, Status::Done | Status::Dropped))
}

pub(crate) const TASK_KEY_PREFIX: &str = "task:";

pub(crate) fn task_path(id: &str) -> PathBuf {
    PathBuf::from(format!("{TASK_KEY_PREFIX}{id}"))
}

fn spec_entry(path: &Path, specs: &Path) -> Entry {
    let relative = path.strip_prefix(specs).unwrap_or(path);
    let label = relative.with_extension("").display().to_string();
    Entry {
        label,
        ..entry(path, Group::Specs)
    }
}

fn entry(path: &Path, group: Group) -> Entry {
    let label = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    Entry {
        path: path.to_path_buf(),
        label,
        task_id: None,
        group,
        status: None,
        read_only: false,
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

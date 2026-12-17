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
    /// File name without `.md`, or the stored task's slug. A nested spec goes
    /// by its own name: its folders are rows above it.
    pub label: String,
    /// Stored task id, shown separately so it can line up the slugs.
    pub task_id: Option<String>,
    pub group: Group,
    /// The folders between `specs/` and a nested spec, outermost first.
    pub folders: Vec<String>,
    /// `in-progress/verify` style, for stored tasks.
    pub status: Option<String>,
    /// A draft the operator approved: the one task whose row wears the
    /// approved icon (`theme::ICONS`). Every task past draft was approved to
    /// get there, so the mark would otherwise sit on every row.
    pub approved_draft: bool,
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

/// A row that folds away everything under it: a folder of nested specs, or
/// the finished tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    /// What the pane keeps the row's state under: `spec:research/sub`,
    /// `tasks:done`.
    pub key: String,
    /// The folder's name, or `done`.
    pub name: String,
    /// The files inside, subfolders included; the tasks, for `done`.
    pub count: usize,
}

/// A heading between file rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heading {
    /// A group's title.
    Group,
    /// A folder of nested specs: the rows under it are indented and fold away.
    Folder(Fold),
    /// The finished tasks, folded away the same way.
    Done(Fold),
}

/// One row of the browser pane: a group's title, a fold row, or a file.
#[derive(Debug, Clone)]
pub struct FlatItem {
    pub group: Group,
    pub heading: Option<Heading>,
    pub entry: Option<Entry>,
    /// The fold row this row sits under, if any: its folder, or `done`.
    pub inside: Option<String>,
    /// How many folders deep the row is; each level indents two columns.
    pub depth: usize,
}

impl FlatItem {
    /// A group's title.
    fn group_title(group: Group) -> Self {
        Self {
            group,
            heading: Some(Heading::Group),
            entry: None,
            inside: None,
            depth: 0,
        }
    }

    /// A fold row; `inside` is the folder it sits in, if any.
    fn fold_row(
        group: Group,
        heading: Heading,
        inside: Option<String>,
        depth: usize,
    ) -> Self {
        Self {
            group,
            heading: Some(heading),
            entry: None,
            inside,
            depth,
        }
    }

    /// A file row, under its folder or `done` when it has one.
    fn file(entry: &Entry, inside: Option<String>) -> Self {
        Self {
            group: entry.group,
            heading: None,
            entry: Some(entry.clone()),
            inside,
            depth: entry.folders.len(),
        }
    }

    /// The fold row this is, when it is one.
    pub fn fold(&self) -> Option<&Fold> {
        match &self.heading {
            Some(Heading::Folder(fold) | Heading::Done(fold)) => Some(fold),
            Some(Heading::Group) | None => None,
        }
    }

    /// Whether both rows are the same file, or the same fold.
    pub fn same_as(&self, other: &FlatItem) -> bool {
        match (self.entry.as_ref(), other.entry.as_ref()) {
            (Some(left), Some(right)) => left.path == right.path,
            (None, None) => self
                .fold()
                .zip(other.fold())
                .is_some_and(|(a, b)| a.key == b.key),
            _ => false,
        }
    }

    /// Whether this is a file row.
    pub fn is_file(&self) -> bool {
        self.entry.is_some()
    }

    /// Whether the cursor may stop here: a file, or a fold row.
    pub fn selectable(&self) -> bool {
        self.entry.is_some() || self.fold().is_some()
    }
}

/// The fold key of the finished tasks.
const DONE: &str = "tasks:done";

fn folder_key(folders: &[String]) -> String {
    format!("spec:{}", folders.join("/"))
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

    /// Rows in display order, every folder open: group titles, files, a fold
    /// row before each folder's rows, and the `done` row before the finished
    /// tasks. Specs list their files first and their folders after, each by
    /// name, at every level.
    pub fn flat(&self) -> Vec<FlatItem> {
        let mut entries: Vec<&Entry> = self.entries.iter().collect();
        // Order only the specs, inside the slots they already hold: a
        // comparator that ordered specs but called every other pair Equal
        // would not be a total order.
        let slots: Vec<usize> = (0..entries.len())
            .filter(|&i| entries[i].group == Group::Specs)
            .collect();
        let mut specs: Vec<&Entry> = slots.iter().map(|&i| entries[i]).collect();
        specs.sort_by(|left, right| {
            left.folders
                .cmp(&right.folders)
                .then_with(|| left.label.cmp(&right.label))
        });
        for (slot, spec) in slots.into_iter().zip(specs) {
            entries[slot] = spec;
        }
        let mut out = Vec::new();
        let mut last: Option<Group> = None;
        let mut done = false;
        let tasks_stale = self.tasks.as_ref().is_some_and(|cache| cache.stale);
        // The folders on the way down to the last spec, outermost first.
        let mut open: Vec<String> = Vec::new();
        for entry in entries {
            if last != Some(entry.group) {
                let group = if entry.group == Group::Tasks && tasks_stale {
                    Group::TasksStale
                } else {
                    entry.group
                };
                out.push(FlatItem::group_title(group));
                last = Some(entry.group);
                done = false;
                open.clear();
            }
            let finished =
                entry.group == Group::Tasks && finished(entry.status.as_deref());
            if finished && !done {
                out.push(FlatItem::fold_row(
                    entry.group,
                    Heading::Done(Fold {
                        key: DONE.to_string(),
                        name: "done".to_string(),
                        count: self.done_count(),
                    }),
                    None,
                    0,
                ));
                done = true;
            }
            // A row for each folder the last spec did not already open; the
            // way back up closes nothing, a row's `inside` says what folds it.
            let keep = open
                .iter()
                .zip(&entry.folders)
                .take_while(|(a, b)| a == b)
                .count();
            open.truncate(keep);
            for depth in keep..entry.folders.len() {
                open.push(entry.folders[depth].clone());
                out.push(FlatItem::fold_row(
                    entry.group,
                    Heading::Folder(Fold {
                        key: folder_key(&open),
                        name: entry.folders[depth].clone(),
                        count: self.specs_in(&open),
                    }),
                    (depth > 0).then(|| folder_key(&open[..depth])),
                    depth,
                ));
            }
            let inside = if finished {
                Some(DONE.to_string())
            } else {
                (!entry.folders.is_empty()).then(|| folder_key(&entry.folders))
            };
            out.push(FlatItem::file(entry, inside));
        }
        out
    }

    /// The finished tasks, which the `done` row counts.
    fn done_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| {
                entry.group == Group::Tasks && finished(entry.status.as_deref())
            })
            .count()
    }

    /// The specs in a folder, its subfolders included.
    fn specs_in(&self, folders: &[String]) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.folders.starts_with(folders))
            .count()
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
                        folders: Vec::new(),
                        status: Some(match task.stage {
                            Some(stage) => format!("{}/{}", task.status, stage),
                            None => task.status.to_string(),
                        }),
                        approved_draft: task.approved
                            && task.status == Status::Draft,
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

/// A spec goes by its file name; the folders between `specs/` and it are
/// rows above it.
fn spec_entry(path: &Path, specs: &Path) -> Entry {
    let relative = path.strip_prefix(specs).unwrap_or(path);
    let folders = relative
        .parent()
        .map(|parent| {
            parent
                .components()
                .map(|component| {
                    component.as_os_str().to_string_lossy().to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    Entry {
        folders,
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
        folders: Vec::new(),
        status: None,
        approved_draft: false,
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
mod tests {
    use super::*;

    fn spec(label: &str) -> Entry {
        let (folders, name) = label.rsplit_once('/').unwrap_or(("", label));
        Entry {
            path: PathBuf::from(format!("specs/{label}.md")),
            label: name.to_string(),
            task_id: None,
            group: Group::Specs,
            folders: folders
                .split('/')
                .filter(|part| !part.is_empty())
                .map(str::to_string)
                .collect(),
            status: None,
            approved_draft: false,
            read_only: false,
        }
    }

    fn task(id: &str, status: Status) -> Entry {
        Entry {
            path: task_path(id),
            label: id.to_string(),
            task_id: Some(id.to_string()),
            group: Group::Tasks,
            folders: Vec::new(),
            status: Some(status.to_string()),
            approved_draft: false,
            read_only: false,
        }
    }

    /// What each row is, indented as the pane shows it: a group title, a
    /// fold with its count, or a file.
    fn shape(rows: &[FlatItem]) -> Vec<String> {
        rows.iter()
            .map(|row| {
                let indent = "  ".repeat(row.depth);
                match (row.heading.as_ref(), row.entry.as_ref()) {
                    (Some(Heading::Group), _) => {
                        format!("── {}", row.group.title())
                    }
                    (Some(Heading::Folder(fold) | Heading::Done(fold)), _) => {
                        format!("{indent}{} ({})", fold.name, fold.count)
                    }
                    (None, Some(entry)) => format!("{indent}{}", entry.label),
                    (None, None) => unreachable!("a row is a heading or a file"),
                }
            })
            .collect()
    }

    #[test]
    fn specs_list_files_first_then_folders_by_name_at_every_level() {
        // Out of order, as a directory walk may list them.
        let browser = Browser::with_entries(vec![
            spec("zeta/c"),
            spec("research/sub/x"),
            spec("research/a"),
            spec("b"),
            spec("research/sub/y"),
            spec("a"),
            spec("research/b"),
        ]);
        assert_eq!(
            shape(&browser.flat()),
            [
                "── specs",
                "a",
                "b",
                "research (4)",
                "  a",
                "  b",
                "  sub (2)",
                "    x",
                "    y",
                "zeta (1)",
                "  c",
            ]
        );
    }

    #[test]
    fn done_tasks_follow_a_fold_row_that_counts_them() {
        // In the cache's order: open work first.
        let browser = Browser::with_entries(vec![
            task("a1", Status::InProgress),
            task("d2", Status::Dropped),
            task("d1", Status::Done),
        ]);
        assert_eq!(
            shape(&browser.flat()),
            ["── tasks", "a1", "done (2)", "d2", "d1"]
        );
        // Nothing finished, no row.
        let browser = Browser::with_entries(vec![task("a1", Status::InProgress)]);
        assert_eq!(shape(&browser.flat()), ["── tasks", "a1"]);
    }

    #[test]
    fn every_row_knows_the_fold_it_sits_under() {
        let browser = Browser::with_entries(vec![
            spec("ctx"),
            spec("research/sub/x"),
            task("a1", Status::Ready),
            task("d1", Status::Done),
        ]);
        let rows = browser.flat();
        let row = |name: &str| {
            rows.iter()
                .find(|row| {
                    row.fold().is_some_and(|fold| fold.name == name)
                        || row
                            .entry
                            .as_ref()
                            .is_some_and(|entry| entry.label == name)
                })
                .unwrap_or_else(|| panic!("no row for {name}"))
        };
        let folder = row("research").fold().unwrap();
        assert_eq!(
            (
                folder.key.as_str(),
                folder.count,
                row("research").inside.as_deref(),
                row("research").depth
            ),
            ("spec:research", 1, None, 0)
        );
        let sub = row("sub").fold().unwrap();
        assert_eq!(
            (
                sub.key.as_str(),
                row("sub").inside.as_deref(),
                row("sub").depth
            ),
            ("spec:research/sub", Some("spec:research"), 1)
        );
        assert_eq!(
            (row("x").inside.as_deref(), row("x").depth),
            (Some("spec:research/sub"), 2)
        );
        assert_eq!((row("ctx").inside.as_deref(), row("ctx").depth), (None, 0));
        assert_eq!(
            (
                row("done").fold().unwrap().key.as_str(),
                row("d1").inside.as_deref()
            ),
            ("tasks:done", Some("tasks:done"))
        );
    }
}

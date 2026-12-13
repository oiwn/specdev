//! A local, incremental snapshot of the tasks in one project. The TUI can
//! show the last snapshot while the server or its remote store is unavailable.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use specdev_api::event::Project;
use specdev_api::paths;
use specdev_api::task::{ListQuery, Task, TaskList};

pub(crate) use super::pipeline::{
    StoreClient, approve_stored, comment_stored, delete_stored, fetch_stored,
    remark_stored, tick_stored,
};
use crate::lock::write_atomic;
use crate::service::Client;

const SNAPSHOT_VERSION: u32 = 1;

/// The on-disk format. `since` is the greatest `updated` value seen, so the
/// next request can ask the server for only newer tasks.
#[derive(Debug, Serialize, Deserialize)]
struct Snapshot {
    v: u32,
    project: String,
    tasks: Vec<Task>,
    since: i64,
    fetched_at: i64,
}

/// The task list needed by the TUI, plus its freshness metadata.
#[derive(Debug, Clone)]
pub(crate) struct Cache {
    pub(crate) tasks: Vec<Task>,
    pub(crate) stale: bool,
    pub(crate) fetched_at: i64,
    project: String,
    since: i64,
    dir: PathBuf,
    /// A snapshot loaded from disk is only a hint until one full fetch has
    /// reconciled it with the store the TUI is connected to now.
    full_refresh_pending: bool,
}

impl Cache {
    /// Load the project's snapshot from `~/.specdev/cache`. A missing,
    /// unreadable, incompatible, or corrupt file is simply an empty cache.
    pub(crate) fn load(project: Project) -> Self {
        Self::load_from(project, &paths::home().join("cache"))
    }

    pub(crate) fn load_from(project: Project, dir: &Path) -> Self {
        let empty = Self::empty(project.id, dir);
        let Ok(text) = fs::read_to_string(empty.path()) else {
            return empty;
        };
        let Ok(snapshot) = serde_json::from_str::<Snapshot>(&text) else {
            return empty;
        };
        if snapshot.v != SNAPSHOT_VERSION || snapshot.project != empty.project {
            return empty;
        }

        let mut tasks = snapshot.tasks;
        sort_tasks(&mut tasks);
        Self {
            tasks,
            stale: true,
            fetched_at: snapshot.fetched_at,
            project: empty.project,
            since: snapshot.since,
            dir: empty.dir,
            full_refresh_pending: true,
        }
    }

    fn empty(project: String, dir: &Path) -> Self {
        Self {
            tasks: Vec::new(),
            stale: true,
            fetched_at: 0,
            project,
            since: 0,
            dir: dir.to_path_buf(),
            full_refresh_pending: true,
        }
    }

    /// Fetch changes and replace the snapshot atomically. A failed request or
    /// write leaves the previous tasks and freshness metadata intact.
    pub(crate) fn refresh(
        &mut self,
        client: &(impl TaskClient + ?Sized),
    ) -> Result<(), String> {
        let full_refresh = self.full_refresh_pending;
        let query = ListQuery {
            updated_since: (!full_refresh).then_some(self.since),
            ..empty_query()
        };
        let list = match client.tasks(&query) {
            Ok(list) => list,
            Err(message) => {
                self.stale = true;
                return Err(message);
            }
        };

        let fetched_at = now_ms();
        let (tasks, since) = if full_refresh {
            replace_snapshot(list.tasks)
        } else {
            self.merge(list.tasks)
        };
        if let Err(error) = self.write(&tasks, since, fetched_at) {
            self.stale = true;
            return Err(error.to_string());
        }

        self.tasks = tasks;
        self.since = since;
        self.fetched_at = fetched_at;
        self.stale = false;
        self.full_refresh_pending = false;
        Ok(())
    }

    /// Replace one task with the store's current copy after a conflict. Unlike
    /// an incremental merge, this deliberately accepts a lower version: the
    /// connected store is authoritative and the cached copy may be from a
    /// different store entirely.
    pub(crate) fn reload(&mut self, task: Task) -> Result<(), String> {
        let fetched_at = now_ms();
        let since = if self.tasks.is_empty() {
            task.updated
        } else {
            self.since.max(task.updated)
        };
        let mut tasks: Vec<Task> = self
            .tasks
            .iter()
            .filter(|current| current.id != task.id)
            .cloned()
            .collect();
        tasks.push(task);
        sort_tasks(&mut tasks);
        if let Err(error) = self.write(&tasks, since, fetched_at) {
            self.stale = true;
            return Err(error.to_string());
        }
        self.tasks = tasks;
        self.since = since;
        self.fetched_at = fetched_at;
        self.stale = false;
        Ok(())
    }

    /// Merge one successful server mutation into the offline snapshot.
    pub(crate) fn put(&mut self, task: Task) -> Result<(), String> {
        let fetched_at = now_ms();
        let (tasks, since) = self.merge(vec![task]);
        if let Err(error) = self.write(&tasks, since, fetched_at) {
            self.stale = true;
            return Err(error.to_string());
        }
        self.tasks = tasks;
        self.since = since;
        self.fetched_at = fetched_at;
        self.stale = false;
        Ok(())
    }

    /// The incremental list has no tombstones. Evict the confirmed deletion
    /// first, and save the eviction even if the list request fails.
    pub(crate) fn refresh_after_delete(
        &mut self,
        client: &(impl TaskClient + ?Sized),
        id: &str,
    ) -> Result<(), String> {
        self.tasks.retain(|task| task.id != id);
        self.refresh(client).map_err(|message| {
            match self.write(&self.tasks, self.since, self.fetched_at) {
                Ok(()) => message,
                Err(error) => format!("{message}; cache write failed: {error}"),
            }
        })
    }

    pub(crate) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// Keep the greatest version of each id, including records absent from an
    /// incremental response. The server's list has no deletion signal.
    fn merge(&self, incoming: Vec<Task>) -> (Vec<Task>, i64) {
        let mut by_id: BTreeMap<String, Task> = self
            .tasks
            .iter()
            .cloned()
            .map(|task| (task.id.clone(), task))
            .collect();
        let mut since = (!self.tasks.is_empty()).then_some(self.since);
        for task in incoming {
            since = Some(since.map_or(task.updated, |seen| seen.max(task.updated)));
            if by_id.get(&task.id).is_none_or(|current| {
                task.version > current.version
                    || (task.version == current.version
                        && task.updated >= current.updated)
            }) {
                by_id.insert(task.id.clone(), task);
            }
        }

        let mut tasks: Vec<Task> = by_id.into_values().collect();
        sort_tasks(&mut tasks);
        (tasks, since.unwrap_or(0))
    }

    fn write(
        &self,
        tasks: &[Task],
        since: i64,
        fetched_at: i64,
    ) -> Result<(), crate::Error> {
        fs::create_dir_all(&self.dir)?;
        let snapshot = Snapshot {
            v: SNAPSHOT_VERSION,
            project: self.project.clone(),
            tasks: tasks.to_vec(),
            since,
            fetched_at,
        };
        let bytes = serde_json::to_vec(&snapshot)
            .map_err(|error| crate::Error::Output(error.to_string()))?;
        write_atomic(&self.path(), bytes)
    }

    fn path(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.project))
    }
}

fn replace_snapshot(mut tasks: Vec<Task>) -> (Vec<Task>, i64) {
    let since = tasks.iter().map(|task| task.updated).max().unwrap_or(0);
    sort_tasks(&mut tasks);
    (tasks, since)
}

fn sort_tasks(tasks: &mut [Task]) {
    tasks.sort_by(|left, right| {
        right
            .updated
            .cmp(&left.updated)
            .then_with(|| left.id.cmp(&right.id))
    });
}

fn empty_query() -> ListQuery {
    ListQuery {
        status: None,
        kind: None,
        priority: None,
        label: None,
        assignee: None,
        updated_since: None,
    }
}

fn now_ms() -> i64 {
    i64::try_from(specdev_api::calllog::now_ms()).unwrap_or(i64::MAX)
}

/// The cache needs only the task-list call, so tests can supply an in-memory
/// client and the TUI can keep using the ordinary socket client.
pub(crate) trait TaskClient {
    fn tasks(&self, query: &ListQuery) -> Result<TaskList, String>;
}

impl TaskClient for Client {
    fn tasks(&self, query: &ListQuery) -> Result<TaskList, String> {
        StoreClient::tasks(self, query)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use specdev_api::task::{Kind, Priority, Risk, Status};
    use tempfile::TempDir;

    use super::*;

    struct FakeClient {
        reply: Result<TaskList, String>,
        queries: RefCell<Vec<ListQuery>>,
    }

    impl FakeClient {
        fn new(reply: Result<TaskList, String>) -> Self {
            Self {
                reply,
                queries: RefCell::new(Vec::new()),
            }
        }
    }

    impl TaskClient for FakeClient {
        fn tasks(&self, query: &ListQuery) -> Result<TaskList, String> {
            self.queries.borrow_mut().push(query.clone());
            self.reply.clone()
        }
    }

    fn project() -> Project {
        Project {
            id: "specdev".into(),
            name: "specdev".into(),
        }
    }

    fn task(id: &str, updated: i64, version: u64) -> Task {
        Task {
            id: id.into(),
            project: project().id,
            slug: None,
            title: format!("Task {id}"),
            kind: Kind::Feature,
            status: Status::Ready,
            stage: None,
            priority: Priority::P2,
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
            created: updated,
            updated,
            version,
        }
    }

    fn list(tasks: Vec<Task>) -> Result<TaskList, String> {
        Ok(TaskList { tasks })
    }

    #[test]
    fn empty_start_then_full_fetch_sorts_and_marks_fresh() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        let mut cache = Cache::load_from(project(), &dir);
        assert!(cache.tasks.is_empty());
        assert!(cache.stale);
        assert_eq!(cache.fetched_at, 0);

        let client = FakeClient::new(list(vec![
            task("aaaa", 10, 1),
            task("bbbb", 30, 1),
            task("cccc", 20, 1),
        ]));
        cache.refresh(&client).unwrap();

        assert!(!cache.stale);
        assert_eq!(
            cache
                .tasks
                .iter()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["bbbb", "cccc", "aaaa"]
        );
        assert_eq!(cache.since, 30);
        assert!(cache.fetched_at > 0);
        assert_eq!(client.queries.borrow()[0].updated_since, None);
    }

    #[test]
    fn an_empty_full_fetch_still_uses_the_incremental_cursor_afterward() {
        let tmp = TempDir::new().unwrap();
        let mut cache = Cache::load_from(project(), &tmp.path().join("cache"));
        let client = FakeClient::new(list(Vec::new()));

        cache.refresh(&client).unwrap();
        cache.refresh(&client).unwrap();

        let queries = client.queries.borrow();
        assert_eq!(queries[0].updated_since, None);
        assert_eq!(queries[1].updated_since, Some(0));
    }

    #[test]
    fn first_refresh_replaces_a_loaded_snapshot_with_the_store_copy() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        let mut cache = Cache::load_from(project(), &dir);
        cache
            .refresh(&FakeClient::new(list(vec![
                task("aaaa", 20, 10),
                task("gone", 30, 4),
            ])))
            .unwrap();
        let mut cache = Cache::load_from(project(), &dir);
        let current = task("aaaa", 5, 3);
        let client = FakeClient::new(list(vec![current.clone()]));

        cache.refresh(&client).unwrap();

        assert_eq!(client.queries.borrow()[0].updated_since, None);
        assert_eq!(cache.tasks, [current]);
        assert_eq!(cache.since, 5);
        assert!(!cache.full_refresh_pending);

        cache.refresh(&client).unwrap();
        assert_eq!(client.queries.borrow()[1].updated_since, Some(5));
    }

    #[test]
    fn conflict_reload_accepts_a_lower_store_version() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        let mut cache = Cache::load_from(project(), &dir);
        cache
            .refresh(&FakeClient::new(list(vec![task("aaaa", 20, 10)])))
            .unwrap();
        let current = task("aaaa", 5, 3);

        cache.reload(current.clone()).unwrap();

        assert_eq!(cache.tasks, [current]);
        assert_eq!(cache.since, 20, "older data must not rewind the cursor");
        assert!(!cache.stale);
    }

    #[test]
    fn incremental_merge_replaces_changed_tasks_and_adds_new_ones() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        let mut cache = Cache::load_from(project(), &dir);
        cache
            .refresh(&FakeClient::new(list(vec![
                task("aaaa", 10, 1),
                task("bbbb", 20, 1),
            ])))
            .unwrap();

        let mut changed = task("aaaa", 30, 2);
        changed.title = "Changed".into();
        let client = FakeClient::new(list(vec![
            task("bbbb", 20, 1),
            changed.clone(),
            task("cccc", 25, 1),
        ]));
        cache.refresh(&client).unwrap();

        assert_eq!(client.queries.borrow()[0].updated_since, Some(20));
        assert_eq!(
            cache
                .tasks
                .iter()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["aaaa", "cccc", "bbbb"]
        );
        assert_eq!(cache.tasks[0], changed);
        assert_eq!(cache.since, 30);
    }

    #[test]
    fn an_older_version_does_not_replace_a_newer_cached_task() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        let mut cache = Cache::load_from(project(), &dir);
        let current = task("aaaa", 20, 3);
        cache
            .refresh(&FakeClient::new(list(vec![current.clone()])))
            .unwrap();

        cache
            .refresh(&FakeClient::new(list(vec![task("aaaa", 30, 2)])))
            .unwrap();
        assert_eq!(cache.tasks, [current]);
        assert_eq!(cache.since, 30);
    }

    #[test]
    fn a_comment_with_the_same_version_replaces_the_updated_timestamp() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        let mut cache = Cache::load_from(project(), &dir);
        cache
            .refresh(&FakeClient::new(list(vec![task("aaaa", 20, 1)])))
            .unwrap();
        let mut commented = task("aaaa", 30, 1);
        commented.title = "Comment refreshed the row".into();

        cache.put(commented.clone()).unwrap();

        assert_eq!(cache.tasks, [commented]);
        assert_eq!(cache.since, 30);
        assert!(!cache.stale);
    }

    #[test]
    fn an_error_keeps_the_old_snapshot_and_marks_it_stale() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        let mut cache = Cache::load_from(project(), &dir);
        cache
            .refresh(&FakeClient::new(list(vec![task("aaaa", 20, 1)])))
            .unwrap();
        let old_tasks = cache.tasks.clone();
        let old_fetched_at = cache.fetched_at;
        let old_since = cache.since;
        let path = cache.path();
        let old_file = fs::read(&path).unwrap();

        let client = FakeClient::new(Err("server unavailable".into()));
        assert_eq!(cache.refresh(&client), Err("server unavailable".into()));
        assert!(cache.stale);
        assert_eq!(cache.tasks, old_tasks);
        assert_eq!(cache.fetched_at, old_fetched_at);
        assert_eq!(cache.since, old_since);
        assert_eq!(fs::read(path).unwrap(), old_file);
        assert_eq!(client.queries.borrow()[0].updated_since, Some(old_since));
    }

    #[test]
    fn a_corrupt_or_unreadable_file_loads_empty_and_is_replaced() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{}.json", project().id));
        fs::write(&path, "not json").unwrap();

        let mut cache = Cache::load_from(project(), &dir);
        assert!(cache.tasks.is_empty());
        assert!(cache.stale);
        cache
            .refresh(&FakeClient::new(list(vec![task("aaaa", 20, 1)])))
            .unwrap();
        assert_eq!(cache.tasks.len(), 1);
        assert!(
            serde_json::from_slice::<Snapshot>(&fs::read(&path).unwrap()).is_ok()
        );

        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let unreadable = Cache::load_from(project(), &dir);
        assert!(unreadable.tasks.is_empty());
        assert!(unreadable.stale);
    }

    #[test]
    fn refresh_writes_one_complete_snapshot_that_round_trips() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        let mut cache = Cache::load_from(project(), &dir);
        let tasks = vec![task("bbbb", 20, 1), task("aaaa", 10, 1)];
        cache
            .refresh(&FakeClient::new(list(tasks.clone())))
            .unwrap();

        let path = cache.path();
        let snapshot: Snapshot =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(snapshot.v, 1);
        assert_eq!(snapshot.project, project().id);
        assert_eq!(snapshot.tasks, cache.tasks);
        assert_eq!(snapshot.since, 20);
        assert_eq!(snapshot.fetched_at, cache.fetched_at);
        let files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(files, [path.file_name().unwrap()]);

        let loaded = Cache::load_from(project(), &dir);
        assert_eq!(loaded.tasks, cache.tasks);
        assert_eq!(loaded.since, cache.since);
        assert_eq!(loaded.fetched_at, cache.fetched_at);
        assert!(loaded.stale);
    }

    #[test]
    fn a_write_error_keeps_the_old_snapshot_and_marks_it_stale() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        let mut cache = Cache::load_from(project(), &dir);
        cache
            .refresh(&FakeClient::new(list(vec![task("aaaa", 20, 1)])))
            .unwrap();
        let old_tasks = cache.tasks.clone();
        let old_fetched_at = cache.fetched_at;

        fs::remove_file(cache.path()).unwrap();
        fs::create_dir(cache.path()).unwrap();
        let error = cache
            .refresh(&FakeClient::new(list(vec![task("bbbb", 30, 1)])))
            .unwrap_err();
        assert!(!error.is_empty(), "{error}");
        assert!(cache.stale);
        assert_eq!(cache.tasks, old_tasks);
        assert_eq!(cache.fetched_at, old_fetched_at);
        assert!(cache.path().is_dir());
    }

    #[test]
    fn a_wrong_project_or_version_loads_empty() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{}.json", project().id));
        fs::write(
            &path,
            serde_json::to_vec(&Snapshot {
                v: 2,
                project: project().id,
                tasks: vec![task("aaaa", 20, 1)],
                since: 20,
                fetched_at: 1,
            })
            .unwrap(),
        )
        .unwrap();
        assert!(Cache::load_from(project(), &dir).tasks.is_empty());

        fs::write(
            &path,
            serde_json::to_vec(&Snapshot {
                v: 1,
                project: "another-project".into(),
                tasks: vec![task("aaaa", 20, 1)],
                since: 20,
                fetched_at: 1,
            })
            .unwrap(),
        )
        .unwrap();
        assert!(Cache::load_from(project(), &dir).tasks.is_empty());
    }
}

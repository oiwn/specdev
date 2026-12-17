//! The server's cache: plain maps in memory, empty after every start.
//! Everything in it can be rebuilt from the project's files, so there is
//! no schema and no migration. Entries are keyed by project id.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use specdev_api::routes::{self, FnMetrics};
use specdev_api::trust::Project;

#[derive(Clone, Default)]
pub struct Store {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    projects: Mutex<HashMap<String, ProjectCache>>,
    parses: AtomicU64,
    /// Held for a whole code refresh, so concurrent requests parse a
    /// changed file once.
    refresh: tokio::sync::Mutex<()>,
}

/// What the server remembers about one project.
#[derive(Default)]
struct ProjectCache {
    /// Code stats by path relative to the project root.
    files: HashMap<String, CachedFile>,
}

/// One source file's metrics, valid while its mtime and size are unchanged.
#[derive(Clone)]
pub struct CachedFile {
    pub mtime: SystemTime,
    pub size: u64,
    pub functions: Vec<FnMetrics>,
    pub parse_error: Option<String>,
}

impl Store {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, ProjectCache>> {
        // A panic while holding the lock leaves plain maps behind; they
        // are still a valid cache.
        self.inner
            .projects
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Record that `project` was resolved; its entry is created on first
    /// sight.
    pub fn touch(&self, project: &Project) {
        self.lock().entry(project.id.clone()).or_default();
    }

    /// Drop everything cached for one project; other projects are
    /// untouched. The entry comes back on the project's next request.
    pub fn reset(&self, project_id: &str) {
        self.lock().remove(project_id);
    }

    /// Entry counts for status.
    pub fn counts(&self) -> routes::Cache {
        let projects = self.lock();
        let files = projects.values().flat_map(|p| p.files.values());
        routes::Cache {
            projects: projects.len() as u64,
            files: files.clone().count() as u64,
            functions: files.map(|f| f.functions.len() as u64).sum(),
            parses: self.inner.parses.load(Ordering::Relaxed),
        }
    }

    /// The lock a code refresh holds from listing files to storing them.
    pub async fn refresh_lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.refresh.lock().await
    }

    /// The cached file, if it was parsed at this mtime and size.
    pub fn fresh_file(
        &self,
        project_id: &str,
        path: &str,
        mtime: SystemTime,
        size: u64,
    ) -> Option<CachedFile> {
        self.lock()
            .get(project_id)?
            .files
            .get(path)
            .filter(|file| file.mtime == mtime && file.size == size)
            .cloned()
    }

    /// Store a freshly parsed file.
    pub fn put_file(&self, project_id: &str, path: String, file: CachedFile) {
        self.inner.parses.fetch_add(1, Ordering::Relaxed);
        self.lock()
            .entry(project_id.to_string())
            .or_default()
            .files
            .insert(path, file);
    }

    /// Forget the project's cached files that `keep` rejects.
    pub fn retain_files(&self, project_id: &str, keep: impl Fn(&str) -> bool) {
        if let Some(project) = self.lock().get_mut(project_id) {
            project.files.retain(|path, _| keep(path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str) -> Project {
        Project {
            id: id.into(),
            name: format!("name-{id}"),
            root: format!("/code/{id}").into(),
        }
    }

    fn file(mtime: SystemTime, functions: usize) -> CachedFile {
        CachedFile {
            mtime,
            size: 10,
            functions: vec![
                FnMetrics {
                    name: "f".into(),
                    line: 1,
                    complexity: 1,
                    nesting: 0,
                    length: 1,
                };
                functions
            ],
            parse_error: None,
        }
    }

    #[test]
    fn projects_are_counted_once_and_reset_drops_only_one() {
        let store = Store::default();
        assert_eq!(store.counts().projects, 0);
        let (a, b) = (project("aaaa"), project("bbbb"));
        store.touch(&a);
        store.touch(&a);
        store.touch(&b);
        assert_eq!(store.counts().projects, 2);

        store.reset(&a.id);
        assert_eq!(store.counts().projects, 1);
        store.touch(&a);
        assert_eq!(store.counts().projects, 2);
    }

    #[test]
    fn files_are_fresh_only_at_the_same_mtime_and_size() {
        let store = Store::default();
        let now = SystemTime::now();
        // The same relative path in two projects: two separate entries.
        store.put_file("aaaa", "src/lib.rs".into(), file(now, 2));
        store.put_file("bbbb", "src/lib.rs".into(), file(now, 1));
        let counts = store.counts();
        assert_eq!((counts.files, counts.functions, counts.parses), (2, 3, 2));

        assert!(store.fresh_file("aaaa", "src/lib.rs", now, 10).is_some());
        assert!(store.fresh_file("aaaa", "src/lib.rs", now, 11).is_none());
        let later = now + std::time::Duration::from_secs(1);
        assert!(store.fresh_file("aaaa", "src/lib.rs", later, 10).is_none());
        assert!(store.fresh_file("cccc", "src/lib.rs", now, 10).is_none());

        store.retain_files("aaaa", |path| path != "src/lib.rs");
        assert_eq!(store.counts().files, 1);
        store.reset("bbbb");
        assert_eq!(store.counts().files, 0);
    }
}

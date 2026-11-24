//! Safety for several `specdev` processes in one checkout.
//!
//! Commands that rewrite task files hold an exclusive `flock` on the
//! `specs/tasks/` directory for their whole read-modify-write, so two agents
//! can't take the same task number or lose each other's log entries. The
//! directory itself is locked, so no lock file appears in the project.
//! Files are written atomically (temp file + rename), so readers never see
//! half a file.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use crate::Error;
use crate::task::TASKS_DIR;

/// Held until dropped; the kernel also releases it if the process dies.
pub struct ProjectLock {
    _dir: File,
}

impl ProjectLock {
    /// Wait for the exclusive lock on `specs/tasks/`. Returns `None` when
    /// the directory is missing, so the command reports its usual error.
    pub fn acquire(root: &Path) -> Result<Option<Self>, Error> {
        let dir = root.join(TASKS_DIR);
        if !dir.is_dir() {
            return Ok(None);
        }
        let file = File::open(&dir)?;
        file.lock()?;
        Ok(Some(Self { _dir: file }))
    }
}

/// Replace `path` with `contents` in one step: write a temp file in the
/// same directory, then rename it over the target. Keeps the target's
/// permissions when it exists.
pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), Error> {
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let name = path
        .file_name()
        .ok_or_else(|| {
            Error::Usage(format!("{} is not a file path", path.display()))
        })?
        .to_string_lossy();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let written = (|| {
        let mut file = File::create(&tmp)?;
        file.write_all(contents.as_ref())?;
        file.sync_all()?;
        if let Ok(meta) = fs::metadata(path) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(written?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn atomic_write_replaces_content_and_keeps_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a.md");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        write_atomic(&path, "new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
        let leftovers: Vec<_> = fs::read_dir(tmp.path()).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "temp file left behind");
    }

    #[test]
    fn atomic_write_creates_missing_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("b.md");
        write_atomic(&path, "hi").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "hi");
    }

    #[test]
    fn lock_excludes_a_second_holder() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join(TASKS_DIR)).unwrap();
        let held = ProjectLock::acquire(tmp.path()).unwrap().unwrap();
        // flock is per open file description: a second open must wait.
        let other = File::open(tmp.path().join(TASKS_DIR)).unwrap();
        assert!(other.try_lock().is_err());
        drop(held);
        assert!(other.try_lock().is_ok());
    }

    #[test]
    fn missing_tasks_dir_takes_no_lock() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(ProjectLock::acquire(tmp.path()).unwrap().is_none());
    }
}

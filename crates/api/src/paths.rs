//! Where things live, and how request paths stay inside a project.

use std::path::{Component, Path, PathBuf};

/// Socket file name inside [`home`].
pub const SOCKET_FILE: &str = "specdev-server.sock";

/// `~/.specdev`, or `SPECDEV_HOME` when set and non-empty.
pub fn home() -> PathBuf {
    match std::env::var_os("SPECDEV_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".specdev"),
    }
}

/// The server socket: `SPECDEV_SERVER_SOCKET` when set and non-empty,
/// otherwise [`SOCKET_FILE`] in [`home`].
pub fn socket_path() -> PathBuf {
    match std::env::var_os("SPECDEV_SERVER_SOCKET") {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => home().join(SOCKET_FILE),
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PathError {
    #[error("path is empty")]
    Empty,
    #[error("path must be relative to the project root (got `{0}`)")]
    Absolute(String),
    #[error("path must not contain `..` (got `{0}`)")]
    ParentDir(String),
    #[error("path leaves the project root (got `{0}`)")]
    Escapes(String),
    #[error("no such file in the project: `{0}`")]
    NotFound(String),
}

/// Check a root-relative path from a request without touching the disk:
/// non-empty, relative, and free of `..`. `.` segments are dropped, so `.`
/// alone means the root itself.
pub fn relative(path: &str) -> Result<PathBuf, PathError> {
    if path.trim().is_empty() {
        return Err(PathError::Empty);
    }
    let mut out = PathBuf::new();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(PathError::ParentDir(path.to_string()));
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(PathError::Absolute(path.to_string()));
            }
        }
    }
    Ok(out)
}

/// Resolve a root-relative path to an existing file or directory that stays
/// inside `root` after following symlinks. Returns the canonical path.
pub fn inside(root: &Path, path: &str) -> Result<PathBuf, PathError> {
    let rel = relative(path)?;
    let not_found = |_| PathError::NotFound(path.to_string());
    let root = root.canonicalize().map_err(not_found)?;
    let full = root.join(rel).canonicalize().map_err(not_found)?;
    if !full.starts_with(&root) {
        return Err(PathError::Escapes(path.to_string()));
    }
    Ok(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_are_normalized_and_checked() {
        assert_eq!(
            relative("src/main.rs").unwrap(),
            PathBuf::from("src/main.rs")
        );
        assert_eq!(
            relative("./src/./lib.rs").unwrap(),
            PathBuf::from("src/lib.rs")
        );
        assert_eq!(relative(".").unwrap(), PathBuf::new());
        assert_eq!(relative(""), Err(PathError::Empty));
        assert!(matches!(
            relative("/etc/passwd"),
            Err(PathError::Absolute(_))
        ));
        assert!(matches!(
            relative("src/../../x"),
            Err(PathError::ParentDir(_))
        ));
    }

    #[test]
    fn inside_follows_symlinks_and_rejects_escapes() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("proj");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("src/lib.rs"), "").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();

        let found = inside(&root, "src/lib.rs").unwrap();
        assert!(found.ends_with("proj/src/lib.rs"));
        assert!(inside(&root, ".").unwrap().ends_with("proj"));
        assert_eq!(
            inside(&root, "link"),
            Err(PathError::Escapes("link".into()))
        );
        assert_eq!(
            inside(&root, "src/missing.rs"),
            Err(PathError::NotFound("src/missing.rs".into()))
        );
    }
}

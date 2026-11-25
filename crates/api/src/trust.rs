//! Which project a request is for. The CLI sends its working directory in
//! the [`ROOT_HEADER`](crate::ROOT_HEADER) header; the server serves only
//! roots that `specdev init` listed in `~/.specdev/trusted.toml`, and picks
//! the longest trusted root containing that directory. Nothing here writes
//! the trust file; `specdev init` is its only writer.
//!
//! ```toml
//! [[root]]
//! path = "/Users/me/code/project"
//! added = "2026-11-10"
//! ```

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Trust file name inside [`crate::paths::home`].
pub const TRUST_FILE: &str = "trusted.toml";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Project {
    /// FNV-1a 64 of the root path, 16 hex digits. An id, not a secret.
    pub id: String,
    pub name: String,
    pub root: PathBuf,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum IdentityError {
    #[error("missing specdev-root header; call the server through the specdev CLI")]
    Missing,
    #[error("specdev-root must be an absolute path (got `{0}`)")]
    NotAbsolute(String),
    #[error("specdev-root must not contain `.` or `..` (got `{0}`)")]
    DotSegment(String),
    #[error("not trusted: run `specdev init` in {path} (trusted roots: {trusted})")]
    NotTrusted { path: String, trusted: String },
    #[error("not a git project: {0} has no .git")]
    NotGit(String),
    #[error("cannot read {0}")]
    TrustFile(String),
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    root: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    path: PathBuf,
}

/// `~/.specdev/trusted.toml`; `SPECDEV_HOME` moves `~/.specdev`.
pub fn trust_file() -> PathBuf {
    crate::paths::home().join(TRUST_FILE)
}

/// Trusted roots. A missing file means nothing is trusted yet. The server
/// reads it on every request, so `specdev init` takes effect without a
/// restart.
pub fn load_trusted(file: &Path) -> Result<Vec<PathBuf>, IdentityError> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        Err(err) => {
            return Err(IdentityError::TrustFile(format!(
                "{}: {err}",
                file.display()
            )));
        }
    };
    let parsed: File = toml::from_str(&text).map_err(|err| {
        IdentityError::TrustFile(format!("{}: {err}", file.display()))
    })?;
    Ok(parsed.root.into_iter().map(|entry| entry.path).collect())
}

/// Resolve the header against the trusted roots: the project is the longest
/// trusted root equal to or containing the header path. The path is checked
/// strictly and never rewritten.
pub fn resolve(
    header: Option<&str>,
    trusted: &[PathBuf],
) -> Result<Project, IdentityError> {
    let value = header.ok_or(IdentityError::Missing)?.trim();
    if !value.starts_with('/') {
        return Err(IdentityError::NotAbsolute(value.to_string()));
    }
    // Checked on the text: `Path::components` silently drops `.`.
    if value.split('/').any(|part| part == "." || part == "..") {
        return Err(IdentityError::DotSegment(value.to_string()));
    }
    let path = Path::new(value);
    let root = trusted
        .iter()
        .filter(|root| path.starts_with(root))
        .max_by_key(|root| root.components().count())
        .ok_or_else(|| IdentityError::NotTrusted {
            path: value.to_string(),
            trusted: if trusted.is_empty() {
                "none".to_string()
            } else {
                trusted
                    .iter()
                    .map(|root| root.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        })?;
    if !root.join(".git").exists() {
        return Err(IdentityError::NotGit(root.display().to_string()));
    }
    Ok(Project::at(root))
}

impl Project {
    /// The project of a root path: its id and name.
    pub fn at(root: &Path) -> Self {
        Self {
            id: project_id(root),
            name: root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            root: root.to_path_buf(),
        }
    }
}

/// FNV-1a 64 of the root path: stable across builds and Rust versions,
/// unlike `DefaultHasher`.
fn project_id(root: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in root.as_os_str().as_encoded_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _tmp: tempfile::TempDir,
        root: PathBuf,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("specdev");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("crates/server")).unwrap();
        Fixture { _tmp: tmp, root }
    }

    fn at(fixture: &Fixture, rel: &str) -> String {
        format!("{}{rel}", fixture.root.display())
    }

    #[test]
    fn exact_root_and_subfolder_resolve_to_the_project() {
        let f = fixture();
        let trusted = vec![f.root.clone()];
        let exact = resolve(Some(&at(&f, "")), &trusted).unwrap();
        assert_eq!(exact.name, "specdev");
        assert_eq!(exact.root, f.root);
        let sub = resolve(Some(&at(&f, "/crates/server")), &trusted).unwrap();
        assert_eq!(sub, exact);
        assert_eq!(exact.id.len(), 16);
    }

    #[test]
    fn a_root_has_its_id_and_name_without_being_trusted() {
        let f = fixture();
        let project = Project::at(&f.root);
        assert_eq!(project.name, "specdev");
        assert!(project.id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(
            project.id,
            resolve(Some(&at(&f, "")), std::slice::from_ref(&f.root))
                .unwrap()
                .id
        );
        assert_eq!(Project::at(Path::new("/")).name, "");
    }

    #[test]
    fn longest_trusted_root_wins() {
        let f = fixture();
        let inner = f.root.join("crates/server");
        std::fs::create_dir(inner.join(".git")).unwrap();
        let trusted = vec![f.root.clone(), inner.clone()];
        let project = resolve(Some(&at(&f, "/crates/server")), &trusted).unwrap();
        assert_eq!(project.root, inner);
    }

    #[test]
    fn invalid_headers_are_errors() {
        let f = fixture();
        let trusted = vec![f.root.clone()];
        let err = |value: Option<&str>| resolve(value, &trusted).unwrap_err();
        assert_eq!(err(None), IdentityError::Missing);
        for relative in ["specdev", "./specdev", "~/code/specdev", "$PWD", ""] {
            assert!(matches!(err(Some(relative)), IdentityError::NotAbsolute(_)));
        }
        for dotted in ["/a/../specdev", "/a/./specdev"] {
            assert!(matches!(err(Some(dotted)), IdentityError::DotSegment(_)));
        }
        // A sibling that only shares a name prefix is not inside the root.
        let sibling = format!("{}-other", f.root.display());
        let message = err(Some(&sibling)).to_string();
        assert!(message.contains("run `specdev init` in"), "{message}");
    }

    #[test]
    fn trusted_root_without_git_is_not_a_project() {
        let f = fixture();
        std::fs::remove_dir(f.root.join(".git")).unwrap();
        let err =
            resolve(Some(&at(&f, "")), std::slice::from_ref(&f.root)).unwrap_err();
        assert!(matches!(err, IdentityError::NotGit(_)));
    }

    #[test]
    fn trust_file_missing_means_nothing_trusted() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("no/.specdev/trusted.toml");
        assert!(load_trusted(&file).unwrap().is_empty());
        let message = resolve(Some("/x"), &[]).unwrap_err().to_string();
        assert!(message.contains("trusted roots: none"), "{message}");
    }

    #[test]
    fn trust_file_written_by_init_parses() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("trusted.toml");
        std::fs::write(
            &file,
            "# mine\n[[root]]\npath = \"/a/b\"\nadded = \"2026-11-10\"\n\n[[root]]\npath = \"/c\"\nadded = \"2026-11-10\"\n",
        )
        .unwrap();
        assert_eq!(
            load_trusted(&file).unwrap(),
            vec![PathBuf::from("/a/b"), PathBuf::from("/c")]
        );
        std::fs::write(&file, "root = 3").unwrap();
        assert!(matches!(
            load_trusted(&file).unwrap_err(),
            IdentityError::TrustFile(_)
        ));
    }
}

//! Which project a request is for. The CLI sends its working directory in
//! the [`ROOT_HEADER`](crate::ROOT_HEADER) header; the server serves only
//! roots that `specdev init` listed in `~/.specdev/trusted.toml`, and picks
//! the longest trusted root containing that directory. Nothing here writes
//! the trust file; `specdev init` is its only writer.
//!
//! ```toml
//! [[root]]
//! path = "/Users/me/code/project"
//! slug = "project"
//! added = "2026-11-10"
//! ```

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Trust file name inside [`crate::paths::home`].
pub const TRUST_FILE: &str = "trusted.toml";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Project {
    /// The trusted root's slug, or one derived from its folder name.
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
    #[error(
        "invalid project slug {slug:?} for {root}: expected [a-z0-9-]{{1,32}} without edge hyphens"
    )]
    InvalidSlug { slug: String, root: String },
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    root: Vec<TrustedRoot>,
}

/// One `[[root]]` in the trust file. An explicit slug keeps the project's
/// identity when its checkout moves; without one the folder name supplies it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrustedRoot {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
}

/// `~/.specdev/trusted.toml`; `SPECDEV_HOME` moves `~/.specdev`.
pub fn trust_file() -> PathBuf {
    crate::paths::home().join(TRUST_FILE)
}

/// Trusted roots. A missing file means nothing is trusted yet. The server
/// reads it on every request, so `specdev init` takes effect without a
/// restart.
pub fn load_trusted(file: &Path) -> Result<Vec<TrustedRoot>, IdentityError> {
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
    Ok(parsed.root)
}

/// Resolve the header against the trusted roots: the project is the longest
/// trusted root equal to or containing the header path. The path is checked
/// strictly and never rewritten.
pub fn resolve(
    header: Option<&str>,
    trusted: &[TrustedRoot],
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
        .filter(|root| path.starts_with(&root.path))
        .max_by_key(|root| root.path.components().count())
        .ok_or_else(|| IdentityError::NotTrusted {
            path: value.to_string(),
            trusted: if trusted.is_empty() {
                "none".to_string()
            } else {
                trusted
                    .iter()
                    .map(|root| root.path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        })?;
    if !root.path.join(".git").exists() {
        return Err(IdentityError::NotGit(root.path.display().to_string()));
    }
    Project::resolve(&root.path, root.slug.as_deref())
}

impl Project {
    /// The project of an untrusted root path, for local call logging. Server
    /// identity always goes through [`resolve`], which reports invalid slugs.
    pub fn at(root: &Path) -> Self {
        Self {
            id: derived_slug(root).unwrap_or_else(|_| "project".into()),
            name: root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            root: root.to_path_buf(),
        }
    }

    fn resolve(root: &Path, slug: Option<&str>) -> Result<Self, IdentityError> {
        let id = match slug {
            Some(slug) => {
                check_slug(slug, root)?;
                slug.to_string()
            }
            None => derived_slug(root)?,
        };
        Ok(Self {
            id,
            name: root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            root: root.to_path_buf(),
        })
    }
}

fn check_slug(slug: &str, root: &Path) -> Result<(), IdentityError> {
    if crate::project::valid_slug(slug) {
        Ok(())
    } else {
        Err(IdentityError::InvalidSlug {
            slug: slug.into(),
            root: root.display().to_string(),
        })
    }
}

/// Lowercase the folder name, collapse every run outside `[a-z0-9]` to one
/// hyphen, trim edge hyphens, and cut to the slug limit.
fn derived_slug(root: &Path) -> Result<String, IdentityError> {
    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut slug = String::new();
    for character in name.to_lowercase().chars() {
        if character.is_ascii_lowercase() || character.is_ascii_digit() {
            slug.push(character);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').chars().take(32).collect::<String>();
    check_slug(&slug, root)?;
    Ok(slug)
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

    fn trusted(root: &Path) -> Vec<TrustedRoot> {
        vec![TrustedRoot {
            path: root.to_path_buf(),
            slug: None,
        }]
    }

    #[test]
    fn exact_root_and_subfolder_resolve_to_the_project() {
        let f = fixture();
        let trusted = trusted(&f.root);
        let exact = resolve(Some(&at(&f, "")), &trusted).unwrap();
        assert_eq!(exact.name, "specdev");
        assert_eq!(exact.root, f.root);
        let sub = resolve(Some(&at(&f, "/crates/server")), &trusted).unwrap();
        assert_eq!(sub, exact);
        assert_eq!(exact.id, "specdev");
    }

    #[test]
    fn a_root_has_its_id_and_name_without_being_trusted() {
        let f = fixture();
        let project = Project::at(&f.root);
        assert_eq!(project.name, "specdev");
        assert_eq!(project.id, "specdev");
        assert_eq!(
            project.id,
            resolve(Some(&at(&f, "")), &trusted(&f.root)).unwrap().id
        );
        assert_eq!(Project::at(Path::new("/")).name, "");
    }

    #[test]
    fn an_explicit_slug_is_the_project_id() {
        let f = fixture();
        let mut root = TrustedRoot {
            path: f.root.clone(),
            slug: Some("stable-project".into()),
        };
        let exact =
            resolve(Some(&at(&f, "")), std::slice::from_ref(&root)).unwrap();
        assert_eq!(exact.id, "stable-project");
        assert_eq!(exact.name, "specdev");
        assert_eq!(
            resolve(Some(&at(&f, "/crates/server")), &[root.clone()])
                .unwrap()
                .id,
            exact.id
        );

        root.slug = Some("Not_Valid".into());
        assert!(matches!(
            resolve(Some(&at(&f, "")), &[root]),
            Err(IdentityError::InvalidSlug { .. })
        ));
    }

    #[test]
    fn two_checkouts_can_resolve_to_the_same_project() {
        let f = fixture();
        let other = f.root.with_file_name("moved-specdev");
        std::fs::create_dir_all(other.join(".git")).unwrap();
        let trusted = [
            TrustedRoot {
                path: f.root.clone(),
                slug: Some("specdev".into()),
            },
            TrustedRoot {
                path: other.clone(),
                slug: Some("specdev".into()),
            },
        ];
        let here = resolve(Some(&at(&f, "")), &trusted).unwrap();
        let there = resolve(Some(other.to_str().unwrap()), &trusted).unwrap();
        assert_eq!(here.id, there.id);
        assert_ne!(here.root, there.root);
    }

    #[test]
    fn folder_names_become_bounded_lowercase_slugs() {
        for (folder, expected) in [
            ("Project.Name", "project-name"),
            ("--Hello---World--", "hello-world"),
            ("A_42--B", "a-42-b"),
            ("already--valid", "already-valid"),
            (&"a".repeat(33), "a".repeat(32).as_str()),
        ] {
            let root = Path::new("/checkout").join(folder);
            assert_eq!(derived_slug(&root).unwrap(), expected, "{folder}");
        }
        for folder in ["---", "é", &format!("{}-tail", "a".repeat(31))] {
            let root = Path::new("/checkout").join(folder);
            assert!(matches!(
                derived_slug(&root),
                Err(IdentityError::InvalidSlug { .. })
            ));
        }
    }

    #[test]
    fn longest_trusted_root_wins() {
        let f = fixture();
        let inner = f.root.join("crates/server");
        std::fs::create_dir(inner.join(".git")).unwrap();
        let mut trusted = trusted(&f.root);
        trusted.push(TrustedRoot {
            path: inner.clone(),
            slug: None,
        });
        let project = resolve(Some(&at(&f, "/crates/server")), &trusted).unwrap();
        assert_eq!(project.root, inner);
        assert_eq!(project.id, "server");
    }

    #[test]
    fn invalid_headers_are_errors() {
        let f = fixture();
        let trusted = trusted(&f.root);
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
        let err = resolve(Some(&at(&f, "")), &trusted(&f.root)).unwrap_err();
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
            "# mine\n[[root]]\npath = \"/a/b\"\nslug = \"stable-project\"\nadded = \"2026-11-10\"\n\n[[root]]\npath = \"/c\"\nadded = \"2026-11-10\"\n",
        )
        .unwrap();
        assert_eq!(
            load_trusted(&file).unwrap(),
            vec![
                TrustedRoot {
                    path: PathBuf::from("/a/b"),
                    slug: Some("stable-project".into()),
                },
                TrustedRoot {
                    path: PathBuf::from("/c"),
                    slug: None,
                },
            ]
        );
        std::fs::write(&file, "root = 3").unwrap();
        assert!(matches!(
            load_trusted(&file).unwrap_err(),
            IdentityError::TrustFile(_)
        ));
    }
}

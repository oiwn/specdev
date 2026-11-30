//! Trusted project roots for `specdev-server`, kept in `~/.specdev/trusted.toml`
//! (`SPECDEV_HOME` moves `~/.specdev`). `init` is the only writer; the
//! server reads the file and serves only the roots listed there.
//!
//! ```toml
//! [[root]]
//! path = "/Users/me/code/project"
//! slug = "project"
//! added = "2026-11-10"
//! ```

use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use specdev_api::trust::{Location, TRUST_FILE as FILE, TrustedRoot};

use crate::Error;

/// What `offer` did; returned for tests and the caller's summary.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    AlreadyTrusted,
    Added,
    Updated,
    Declined,
    NotGitRoot,
    NoTerminal,
}

/// `~/.specdev`, or `SPECDEV_HOME` when set.
pub fn home() -> PathBuf {
    specdev_api::paths::home()
}

/// The directory `init` runs in, spelled the way the shell sees it.
/// `$PWD` keeps symlinked spellings (`/tmp/x`) that `getcwd` resolves
/// (`/private/tmp/x`); clients send `$PWD`, so trust must match it. Use it
/// only when it names the same directory as the real working directory.
pub fn project_root() -> Result<PathBuf, Error> {
    use std::os::unix::fs::MetadataExt;
    let cwd = std::env::current_dir()?;
    if let Some(pwd) = std::env::var_os("PWD").map(PathBuf::from)
        && pwd.is_absolute()
        && let (Ok(a), Ok(b)) = (fs::metadata(&pwd), fs::metadata(&cwd))
        && a.dev() == b.dev()
        && a.ino() == b.ino()
    {
        return Ok(pwd);
    }
    Ok(cwd)
}

/// Trust `root` for specdev-server unless it already is. `yes` trusts without
/// asking; otherwise `input` answers the y/N prompt, and `None` (no terminal)
/// skips with a hint, so agents running `init` never hang. An explicit slug
/// changes an already trusted root without another trust prompt.
pub fn offer(
    root: &Path,
    dir: &Path,
    slug: Option<&str>,
    yes: bool,
    input: Option<&mut dyn BufRead>,
) -> Result<Outcome, Error> {
    if !root.join(".git").exists() {
        println!(
            "specdev-server trust: {} is not a git project root; skipped.",
            root.display()
        );
        return Ok(Outcome::NotGitRoot);
    }
    let file = dir.join(FILE);
    let trusted = specdev_api::trust::load_trusted(&file)
        .map_err(|err| Error::Config(err.to_string()))?;
    let current = trusted.iter().find(|entry| entry.path == root);
    let slug = match slug {
        Some(slug) => check_slug(slug, root)?,
        None => current
            .and_then(|entry| entry.slug.clone())
            .map_or_else(|| derived_slug(root), Ok)?,
    };
    if let Some(entry) = current {
        if entry.slug.as_deref() == Some(slug.as_str()) {
            return Ok(Outcome::AlreadyTrusted);
        }
        let previous = entry.slug.as_deref().unwrap_or("(derived)");
        println!(
            "Updating project slug for {}: {previous} → {slug}.",
            root.display()
        );
        update_slug(root, &file, &slug)?;
        println!("Updated {} (in {}).", root.display(), file.display());
        return Ok(Outcome::Updated);
    }
    if !yes {
        let Some(input) = input else {
            println!(
                "specdev-server trust: {} is not trusted; run `specdev init` in a terminal (or `specdev init -y`) to let specdev-server read it.",
                root.display()
            );
            return Ok(Outcome::NoTerminal);
        };
        print!("Trust {} for specdev-server? [y/N] ", root.display());
        std::io::stdout().flush()?;
        let mut answer = String::new();
        input.read_line(&mut answer)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("Not trusted.");
            return Ok(Outcome::Declined);
        }
    }
    add(root, &slug, dir, &file)?;
    println!("Trusted {} (in {}).", root.display(), file.display());
    Ok(Outcome::Added)
}

/// The current project's slug, including when called from a subfolder of a
/// trusted or untrusted git repository. Outside a repository, keep the local
/// folder-name fallback used for call logging.
pub fn project_slug(root: &Path) -> Result<String, Error> {
    let file = home().join(FILE);
    let trusted = specdev_api::trust::load_trusted(&file)
        .map_err(|err| Error::Config(err.to_string()))?;
    project_slug_at(root, &trusted)
}

fn project_slug_at(root: &Path, trusted: &[TrustedRoot]) -> Result<String, Error> {
    match specdev_api::trust::locate(root, trusted) {
        Location::Project(entry) => entry
            .slug
            .clone()
            .map_or_else(|| derived_slug(&entry.path), Ok),
        Location::Candidate { root } => derived_slug(&root),
        Location::Outside => derived_slug(root),
    }
}

/// Append one `[[root]]` entry, creating `dir` (mode 0700) when missing.
/// Appending keeps any comments or entries already in the file.
fn add(root: &Path, slug: &str, dir: &Path, file: &Path) -> Result<(), Error> {
    use std::os::unix::fs::DirBuilderExt;
    if !dir.is_dir() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let path = root.to_str().ok_or_else(|| {
        Error::Usage(format!("{} is not valid UTF-8", root.display()))
    })?;
    let entry = format!(
        "[[root]]\npath = {}\nslug = {}\nadded = \"{}\"\n",
        toml::Value::String(path.to_string()),
        toml::Value::String(slug.to_string()),
        chrono::Local::now().format("%Y-%m-%d")
    );
    let existing = fs::read_to_string(file).unwrap_or_default();
    let separator = match existing.as_str() {
        "" => "",
        text if text.ends_with("\n\n") => "",
        text if text.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    fs::write(file, format!("{existing}{separator}{entry}"))?;
    Ok(())
}

/// Change only the matching root's slug line, preserving comments and every
/// other byte in the trust file.
fn update_slug(root: &Path, file: &Path, slug: &str) -> Result<(), Error> {
    let text = fs::read_to_string(file)?;
    let Some((start, end)) = root_section(&text, root)? else {
        return Err(Error::Config(format!(
            "{} disappeared from {} while updating its slug",
            root.display(),
            file.display()
        )));
    };
    let section = &text[start..end];
    let replacement = insert_or_replace_slug(section, slug)?;
    fs::write(
        file,
        format!("{}{}{}", &text[..start], replacement, &text[end..]),
    )?;
    Ok(())
}

fn root_section(text: &str, root: &Path) -> Result<Option<(usize, usize)>, Error> {
    let mut start = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("[[") {
            if let Some(begin) = start.take()
                && section_root(&text[begin..offset])?.as_deref() == Some(root)
            {
                return Ok(Some((begin, offset)));
            }
            start = (trimmed == "[[root]]").then_some(offset);
        }
        offset += line.len();
    }
    if let Some(begin) = start
        && section_root(&text[begin..offset])?.as_deref() == Some(root)
    {
        return Ok(Some((begin, offset)));
    }
    Ok(None)
}

fn section_root(section: &str) -> Result<Option<PathBuf>, Error> {
    let value: toml::Value = toml::from_str(section)
        .map_err(|err| Error::Config(format!("invalid trusted.toml: {err}")))?;
    Ok(value
        .get("root")
        .and_then(toml::Value::as_array)
        .and_then(|roots| roots.first())
        .and_then(|root| root.get("path"))
        .and_then(toml::Value::as_str)
        .map(PathBuf::from))
}

fn insert_or_replace_slug(section: &str, slug: &str) -> Result<String, Error> {
    let value = toml::Value::String(slug.to_string()).to_string();
    let mut offset = 0;
    let mut path_end = None;
    for line in section.split_inclusive('\n') {
        if let Some((key, _)) = line.split_once('=')
            && key.trim() == "slug"
        {
            let indent = &line[..line.len() - line.trim_start().len()];
            let comment = line.split_once('#').map(|(_, comment)| {
                format!(" #{}", comment.trim_end_matches(['\r', '\n']))
            });
            let ending = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            let mut replacement = format!("{indent}slug = {value}");
            if let Some(comment) = comment {
                replacement.push_str(&comment);
            }
            replacement.push_str(ending);
            return Ok(format!(
                "{}{}{}",
                &section[..offset],
                replacement,
                &section[offset + line.len()..]
            ));
        }
        if line
            .split_once('=')
            .is_some_and(|(key, _)| key.trim() == "path")
        {
            path_end = Some(offset + line.len());
        }
        offset += line.len();
    }
    let insert_at = path_end.ok_or_else(|| {
        Error::Config("trusted root has no path; run `specdev init` again".into())
    })?;
    let prefix = &section[..insert_at];
    let separator = if prefix.ends_with('\n') { "" } else { "\n" };
    Ok(format!(
        "{prefix}{separator}slug = {value}\n{}",
        &section[insert_at..]
    ))
}

fn check_slug(slug: &str, root: &Path) -> Result<String, Error> {
    if specdev_api::project::valid_slug(slug) {
        Ok(slug.to_string())
    } else {
        Err(Error::Usage(format!(
            "invalid project slug {slug:?} for {}: expected [a-z0-9-]{{1,32}} without edge hyphens",
            root.display()
        )))
    }
}

/// Lowercase the folder name, collapse every run outside `[a-z0-9]` to one
/// hyphen, trim edge hyphens, and cut to the slug limit. This intentionally
/// mirrors `specdev_api::trust::derived_slug`.
fn derived_slug(root: &Path) -> Result<String, Error> {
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
    check_slug(&slug, root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn project() -> TempDir {
        let tmp = TempDir::new().unwrap();
        fs::create_dir(tmp.path().join(".git")).unwrap();
        tmp
    }

    #[test]
    fn yes_creates_dir_and_file_then_stays_idempotent() {
        let root = project();
        let home = TempDir::new().unwrap();
        let dir = home.path().join(".specdev");
        assert_eq!(
            offer(root.path(), &dir, None, true, None).unwrap(),
            Outcome::Added
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            offer(root.path(), &dir, None, true, None).unwrap(),
            Outcome::AlreadyTrusted
        );
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        assert_eq!(text.matches("[[root]]").count(), 1);
        let trusted = specdev_api::trust::load_trusted(&dir.join(FILE)).unwrap();
        assert_eq!(
            trusted[0].slug.as_deref(),
            Some(derived_slug(root.path()).unwrap().as_str())
        );
    }

    #[test]
    fn prompt_answers_and_existing_entries_are_kept() {
        let first = project();
        let second = project();
        let home = TempDir::new().unwrap();
        let dir = home.path().to_path_buf();
        fs::write(dir.join(FILE), "# my roots\n").unwrap();
        let mut no: &[u8] = b"n\n";
        assert_eq!(
            offer(first.path(), &dir, None, false, Some(&mut no)).unwrap(),
            Outcome::Declined
        );
        let mut yes: &[u8] = b"Y\n";
        assert_eq!(
            offer(first.path(), &dir, None, false, Some(&mut yes)).unwrap(),
            Outcome::Added
        );
        offer(second.path(), &dir, None, true, None).unwrap();
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(text.starts_with("# my roots\n"));
        let trusted = specdev_api::trust::load_trusted(&dir.join(FILE)).unwrap();
        assert_eq!(trusted.len(), 2);
    }

    #[test]
    fn no_terminal_and_non_git_root_write_nothing() {
        let home = TempDir::new().unwrap();
        let dir = home.path().join(".specdev");
        let root = project();
        assert_eq!(
            offer(root.path(), &dir, None, false, None).unwrap(),
            Outcome::NoTerminal
        );
        let plain = TempDir::new().unwrap();
        assert_eq!(
            offer(plain.path(), &dir, None, true, None).unwrap(),
            Outcome::NotGitRoot
        );
        assert!(!dir.exists());
    }

    #[test]
    fn an_explicit_slug_updates_one_entry_without_losing_comments() {
        let root = project();
        let other = project();
        let dir = TempDir::new().unwrap();
        let file = dir.path().join(FILE);
        let other_entry = format!(
            "[[root]]\npath = {}\nslug = \"other\"\nadded = \"2026-11-01\"\n",
            toml::Value::String(other.path().to_string_lossy().into_owned())
        );
        fs::write(
            &file,
            format!(
                "# keep this comment\n[[root]]\npath = {}\nslug = \"old\" # keep this note\nadded = \"2026-11-02\"\n\n{other_entry}",
                toml::Value::String(root.path().to_string_lossy().into_owned())
            ),
        )
        .unwrap();

        assert_eq!(
            offer(root.path(), dir.path(), Some("stable-project"), false, None)
                .unwrap(),
            Outcome::Updated
        );
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# keep this comment\n"), "{text}");
        assert!(
            text.contains("slug = \"stable-project\" # keep this note\n"),
            "{text}"
        );
        assert!(text.ends_with(&other_entry), "{text}");
        let trusted = specdev_api::trust::load_trusted(&file).unwrap();
        assert_eq!(trusted[0].slug.as_deref(), Some("stable-project"));
        assert_eq!(trusted[1].slug.as_deref(), Some("other"));

        assert_eq!(
            offer(root.path(), dir.path(), None, false, None).unwrap(),
            Outcome::AlreadyTrusted
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn derived_slugs_match_the_server_rule() {
        for (folder, expected) in [
            ("Project.Name", "project-name"),
            ("--Hello---World--", "hello-world"),
            ("A_42--B", "a-42-b"),
            ("already--valid", "already-valid"),
        ] {
            let root = Path::new("/checkout").join(folder);
            assert_eq!(derived_slug(&root).unwrap(), expected);
        }
        for folder in ["---", "é", &format!("{}-tail", "a".repeat(31))] {
            assert!(derived_slug(&Path::new("/checkout").join(folder)).is_err());
        }
    }

    #[test]
    fn project_slug_uses_the_classified_root() {
        let root = project();
        let nested = root.path().join("src/nested");
        fs::create_dir_all(&nested).unwrap();
        assert_eq!(
            project_slug_at(&nested, &[]).unwrap(),
            derived_slug(root.path()).unwrap()
        );

        let trusted = [TrustedRoot {
            path: root.path().to_path_buf(),
            slug: Some("stable-project".into()),
        }];
        assert_eq!(
            project_slug_at(&nested, &trusted).unwrap(),
            "stable-project"
        );

        let outside = TempDir::new().unwrap();
        assert_eq!(
            project_slug_at(outside.path(), &trusted).unwrap(),
            derived_slug(outside.path()).unwrap()
        );
    }

    #[test]
    fn an_invalid_explicit_slug_never_writes_trust() {
        let root = project();
        let dir = TempDir::new().unwrap();
        let error = offer(root.path(), dir.path(), Some("Not_Valid"), true, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("invalid project slug"), "{error}");
        assert!(!dir.path().join(FILE).exists());
    }
}

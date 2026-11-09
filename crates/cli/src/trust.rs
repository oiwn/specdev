//! Trusted project roots for `specdev-mcp`, kept in `~/.specdev/trusted.toml`
//! (`SPECDEV_HOME` moves `~/.specdev`). `init` is the only writer; the MCP
//! server reads the file and serves only the roots listed there.
//!
//! ```toml
//! [[root]]
//! path = "/Users/me/code/project"
//! added = "2026-11-10"
//! ```

use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Error;

const FILE: &str = "trusted.toml";

#[derive(Deserialize)]
struct TrustFile {
    #[serde(default)]
    root: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    path: String,
}

/// What `offer` did; returned for tests and the caller's summary.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    AlreadyTrusted,
    Added,
    Declined,
    NotGitRoot,
    NoTerminal,
}

/// `~/.specdev`, or `SPECDEV_HOME` when set.
pub fn home() -> PathBuf {
    match std::env::var_os("SPECDEV_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => crate::skill::home_dir().join(".specdev"),
    }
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

/// Trust `root` for specdev-mcp unless it already is. `yes` trusts without
/// asking; otherwise `input` answers the y/N prompt, and `None` (no terminal)
/// skips with a hint, so agents running `init` never hang.
pub fn offer(
    root: &Path,
    dir: &Path,
    yes: bool,
    input: Option<&mut dyn BufRead>,
) -> Result<Outcome, Error> {
    if !root.join(".git").exists() {
        println!(
            "specdev-mcp trust: {} is not a git project root; skipped.",
            root.display()
        );
        return Ok(Outcome::NotGitRoot);
    }
    let file = dir.join(FILE);
    if is_trusted(root, &file)? {
        return Ok(Outcome::AlreadyTrusted);
    }
    if !yes {
        let Some(input) = input else {
            println!(
                "specdev-mcp trust: {} is not trusted; run `specdev init` in a terminal (or `specdev init -y`) to let specdev-mcp read it.",
                root.display()
            );
            return Ok(Outcome::NoTerminal);
        };
        print!("Trust {} for specdev-mcp? [y/N] ", root.display());
        std::io::stdout().flush()?;
        let mut answer = String::new();
        input.read_line(&mut answer)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("Not trusted.");
            return Ok(Outcome::Declined);
        }
    }
    add(root, dir, &file)?;
    println!("Trusted {} (in {}).", root.display(), file.display());
    Ok(Outcome::Added)
}

fn is_trusted(root: &Path, file: &Path) -> Result<bool, Error> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(false);
        }
        Err(err) => return Err(err.into()),
    };
    let parsed: TrustFile = toml::from_str(&text)
        .map_err(|err| Error::Config(format!("{}: {err}", file.display())))?;
    Ok(parsed
        .root
        .iter()
        .any(|entry| Path::new(&entry.path) == root))
}

/// Append one `[[root]]` entry, creating `dir` (mode 0700) when missing.
/// Appending keeps any comments or entries already in the file.
fn add(root: &Path, dir: &Path, file: &Path) -> Result<(), Error> {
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
        "[[root]]\npath = {}\nadded = \"{}\"\n",
        toml::Value::String(path.to_string()),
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
            offer(root.path(), &dir, true, None).unwrap(),
            Outcome::Added
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            offer(root.path(), &dir, true, None).unwrap(),
            Outcome::AlreadyTrusted
        );
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        assert_eq!(text.matches("[[root]]").count(), 1);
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
            offer(first.path(), &dir, false, Some(&mut no)).unwrap(),
            Outcome::Declined
        );
        let mut yes: &[u8] = b"Y\n";
        assert_eq!(
            offer(first.path(), &dir, false, Some(&mut yes)).unwrap(),
            Outcome::Added
        );
        offer(second.path(), &dir, true, None).unwrap();
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(text.starts_with("# my roots\n"));
        let parsed: TrustFile = toml::from_str(&text).unwrap();
        assert_eq!(parsed.root.len(), 2);
    }

    #[test]
    fn no_terminal_and_non_git_root_write_nothing() {
        let home = TempDir::new().unwrap();
        let dir = home.path().join(".specdev");
        let root = project();
        assert_eq!(
            offer(root.path(), &dir, false, None).unwrap(),
            Outcome::NoTerminal
        );
        let plain = TempDir::new().unwrap();
        assert_eq!(
            offer(plain.path(), &dir, true, None).unwrap(),
            Outcome::NotGitRoot
        );
        assert!(!dir.exists());
    }
}

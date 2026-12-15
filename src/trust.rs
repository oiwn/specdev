//! Trusted project roots for `specdev-server`, kept in `~/.specdev/trusted.toml`
//! (`SPECDEV_HOME` moves `~/.specdev`). `init` and `project rename` are the
//! only writers; the server reads the file and serves only the roots listed
//! there. A project is named by its folder, so new entries carry no `slug`
//! line; the ones older versions wrote are still read.
//!
//! ```toml
//! [[root]]
//! path = "/Users/me/code/project"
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
/// skips with a hint, so agents running `init` never hang. A folder that was
/// renamed since it was trusted shows up as a trusted path that no longer
/// exists; `offer` prints the `project rename` that moves its stored project.
pub fn offer(
    root: &Path,
    dir: &Path,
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
    let trusted = load(&file)?;
    if trusted.iter().any(|entry| entry.path == root) {
        return Ok(Outcome::AlreadyTrusted);
    }
    for hint in gone_folders(&trusted) {
        println!("{hint}");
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
        if !answer_yes(input)? {
            println!("Not trusted.");
            return Ok(Outcome::Declined);
        }
    }
    add(root, dir, &file)?;
    println!("Trusted {} (in {}).", root.display(), file.display());
    Ok(Outcome::Added)
}

/// The answer to a y/N prompt on the next line of `input`: only `y` or
/// `yes` (in any case) accepts; anything else, an empty line included, declines.
pub(crate) fn answer_yes(input: &mut dyn BufRead) -> Result<bool, Error> {
    let mut answer = String::new();
    input.read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

/// One line per trusted folder that no longer exists, naming the rename that
/// moves its stored project, for whoever now sits in that folder under a new
/// name. Printed only: `init` trusts what it is asked to trust.
fn gone_folders(trusted: &[TrustedRoot]) -> Vec<String> {
    trusted
        .iter()
        .filter(|entry| !entry.path.exists())
        .filter_map(|entry| slug_of(entry).map(|slug| (entry, slug)))
        .map(|(entry, slug)| {
            format!(
                "trusted folder {} no longer exists; if this folder is it, run `specdev project rename {slug}`",
                entry.path.display()
            )
        })
        .collect()
}

/// A trusted entry's project: its explicit slug, or the one its folder name
/// gives it. `None` when the folder name gives no valid slug.
fn slug_of(entry: &TrustedRoot) -> Option<String> {
    entry
        .slug
        .clone()
        .or_else(|| derived_slug(&entry.path).ok())
}

/// The current project's slug, including when called from a subfolder of a
/// trusted or untrusted git repository. Outside a repository, keep the local
/// folder-name fallback used for call logging.
pub fn project_slug(root: &Path) -> Result<String, Error> {
    let file = home().join(FILE);
    let trusted = load(&file)?;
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

fn load(file: &Path) -> Result<Vec<TrustedRoot>, Error> {
    specdev_api::trust::load_trusted(file)
        .map_err(|err| Error::Config(err.to_string()))
}

/// Append one `[[root]]` entry, creating `dir` (mode 0700) when missing.
/// Appending keeps any comments or entries already in the file. The entry has
/// no `slug` line: the folder names the project.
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

/// `project rename` moved the stored project `old` to the name of `root`'s
/// folder: make the trust file follow. A root without an entry takes over the
/// entry left behind under a path that no longer exists and named `old`, or
/// gets a plain one when there is none. A root that `init` already trusted
/// keeps its entry, which loses its `slug` line, and the one left behind
/// goes. Comment lines and every byte outside the entries touched stay.
pub fn renamed(root: &Path, dir: &Path, old: &str) -> Result<(), Error> {
    let file = dir.join(FILE);
    let trusted = load(&file)?;
    let gone = trusted.iter().find(|entry| {
        !entry.path.exists() && slug_of(entry).as_deref() == Some(old)
    });
    if !trusted.iter().any(|entry| entry.path == root) {
        return match gone {
            Some(gone) => {
                edit(&file, |text| repointed(text, &gone.path, Some(root)))
            }
            None => add(root, dir, &file),
        };
    }
    edit(&file, |text| {
        let text = repointed(text, root, None)?;
        match gone {
            Some(gone) => without_entry(&text, &gone.path),
            None => Ok(text),
        }
    })
}

/// Apply `change` to the trust file's text and write it back when it changed.
fn edit(
    file: &Path,
    change: impl FnOnce(&str) -> Result<String, Error>,
) -> Result<(), Error> {
    let text = fs::read_to_string(file)?;
    let changed = change(&text)?;
    if changed != text {
        fs::write(file, changed)?;
    }
    Ok(())
}

/// The start and end of the root `root`'s section in the trust file's text.
fn section_of(text: &str, root: &Path) -> Result<(usize, usize), Error> {
    root_section(text, root)?.ok_or_else(|| {
        Error::Config(format!(
            "{} is no longer in the trust file, which changed while it was renamed",
            root.display()
        ))
    })
}

/// `text` with the section of the root `root` rewritten: its `path` becomes
/// `new` when one is given, and its `slug` line goes. Nothing else changes.
fn repointed(text: &str, root: &Path, new: Option<&Path>) -> Result<String, Error> {
    let (start, end) = section_of(text, root)?;
    let replacement = rewrite_section(&text[start..end], new)?;
    Ok(format!("{}{}{}", &text[..start], replacement, &text[end..]))
}

/// `text` without the section of the root `root`. The entry's own lines go
/// with it, its header and `key = value` lines (a note on one of them
/// included); a comment line could belong to a neighbouring entry, so every
/// comment line stays. The gap the entry leaves closes: the blank lines after
/// it go, or the ones before it when it was the last entry.
fn without_entry(text: &str, root: &Path) -> Result<String, Error> {
    let (start, end) = section_of(text, root)?;
    let mut kept: Vec<&str> = text[start..end]
        .split_inclusive('\n')
        .skip(1)
        .filter(|line| key_of(line).is_none())
        .collect();
    while kept.first().is_some_and(|line| line.trim().is_empty()) {
        kept.remove(0);
    }
    let mut before: Vec<&str> = text[..start].split_inclusive('\n').collect();
    if kept.is_empty() && text[end..].is_empty() {
        // The last entry went: the file ends right after the one before it.
        while before.last().is_some_and(|line| line.trim().is_empty()) {
            before.pop();
        }
    }
    Ok(format!(
        "{}{}{}",
        before.concat(),
        kept.concat(),
        &text[end..]
    ))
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

/// One `[[root]]` section with its `path` line set to `new` (when given) and
/// its `slug` line removed. Every other line is kept as it is; a comment that
/// shared the `slug` line stays as a comment line of its own.
fn rewrite_section(section: &str, new: Option<&Path>) -> Result<String, Error> {
    let path = new.map(toml_string).transpose()?;
    let mut out = String::with_capacity(section.len());
    let mut path_written = false;
    for line in section.split_inclusive('\n') {
        match key_of(line) {
            Some("slug") => out.push_str(&comment_only(line)),
            Some("path") if path.is_some() && !path_written => {
                out.push_str(&key_line(
                    "path",
                    path.as_deref().unwrap_or_default(),
                    line,
                ));
                path_written = true;
            }
            _ => out.push_str(line),
        }
    }
    Ok(out)
}

/// The key of a `key = value` line; `None` for any other line, a comment or
/// a blank one included.
fn key_of(line: &str) -> Option<&str> {
    let (key, _) = line.split_once('=')?;
    let key = key.trim();
    (!key.is_empty() && !key.starts_with('#')).then_some(key)
}

/// `root` as a TOML string value.
fn toml_string(root: &Path) -> Result<String, Error> {
    root.to_str()
        .map(|root| toml::Value::String(root.to_string()).to_string())
        .ok_or_else(|| {
            Error::Usage(format!("{} is not valid UTF-8", root.display()))
        })
}

/// `key = value` on `line`'s indentation, line ending, and trailing comment.
fn key_line(key: &str, value: &str, line: &str) -> String {
    let comment = trailing_comment(line).map_or(String::new(), |at| {
        format!(" {}", line[at..].trim_end_matches(['\r', '\n']))
    });
    format!(
        "{}{key} = {value}{comment}{}",
        indent_of(line),
        line_ending(line)
    )
}

/// `line` reduced to its trailing comment, so a `slug` line that carried a
/// note keeps it; nothing when the line has none.
fn comment_only(line: &str) -> String {
    trailing_comment(line).map_or(String::new(), |at| {
        format!("{}{}", indent_of(line), &line[at..])
    })
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// Where the `# ...` comment at the end of a `key = value` line starts,
/// outside its strings.
fn trailing_comment(line: &str) -> Option<usize> {
    let mut quote = None;
    for (index, character) in line.char_indices() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => {}
            None if character == '"' || character == '\'' => {
                quote = Some(character)
            }
            None if character == '#' => return Some(index),
            None => {}
        }
    }
    None
}

fn line_ending(line: &str) -> &str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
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
pub(crate) fn derived_slug(root: &Path) -> Result<String, Error> {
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

    /// `path` the way the trust file spells it.
    fn quoted(path: &Path) -> String {
        toml::Value::String(path.to_string_lossy().into_owned()).to_string()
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
        assert!(
            text.starts_with(&format!(
                "[[root]]\npath = {}\nadded = ",
                quoted(root.path())
            )),
            "{text}"
        );
        assert!(
            !text.contains("slug"),
            "the folder names the project: {text}"
        );
        let trusted = load(&dir.join(FILE)).unwrap();
        assert_eq!(trusted[0].slug, None);
        assert_eq!(
            project_slug_at(root.path(), &trusted).unwrap(),
            derived_slug(root.path()).unwrap()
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
        assert!(!text.contains("slug"), "{text}");
        let trusted = load(&dir.join(FILE)).unwrap();
        assert_eq!(trusted.len(), 2);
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

    #[test]
    fn only_y_or_yes_accepts() {
        for (answer, expected) in [
            ("y\n", true),
            (" Yes \n", true),
            ("Y", true),
            ("n\n", false),
            ("", false),
            ("ye\n", false),
            ("yes please\n", false),
        ] {
            let mut input: &[u8] = answer.as_bytes();
            assert_eq!(answer_yes(&mut input).unwrap(), expected, "{answer:?}");
        }
    }

    #[test]
    fn gone_folders_point_at_the_rename_of_their_project() {
        let live = project();
        let trusted = [
            TrustedRoot {
                path: PathBuf::from("/gone/alpha"),
                slug: Some("alpha".into()),
            },
            TrustedRoot {
                path: PathBuf::from("/gone/Project.Name"),
                slug: None,
            },
            TrustedRoot {
                path: live.path().to_path_buf(),
                slug: Some("live".into()),
            },
            TrustedRoot {
                path: PathBuf::from("/gone/é"),
                slug: None,
            },
        ];
        assert_eq!(
            gone_folders(&trusted),
            [
                "trusted folder /gone/alpha no longer exists; if this folder is it, run `specdev project rename alpha`",
                "trusted folder /gone/Project.Name no longer exists; if this folder is it, run `specdev project rename project-name`",
            ]
        );
        assert!(gone_folders(&[]).is_empty());
    }

    #[test]
    fn a_renamed_folder_takes_over_the_entry_left_under_its_old_path() {
        let root = project();
        let other = project();
        let dir = TempDir::new().unwrap();
        let file = dir.path().join(FILE);
        let other_entry = format!(
            "[[root]]\npath = {}\nslug = \"other\" # another note\nadded = \"2026-11-01\"\n",
            quoted(other.path())
        );
        fs::write(
            &file,
            format!(
                "# keep this comment\n[[root]]\npath = \"/gone/alpha\" # my main project\nslug = \"alpha\" # keep this note\nadded = \"2026-11-02\"\n\n{other_entry}"
            ),
        )
        .unwrap();

        renamed(root.path(), dir.path(), "alpha").unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(
            text,
            format!(
                "# keep this comment\n[[root]]\npath = {} # my main project\n# keep this note\nadded = \"2026-11-02\"\n\n{other_entry}",
                quoted(root.path())
            )
        );
        let trusted = load(&file).unwrap();
        assert_eq!(
            trusted[0],
            TrustedRoot {
                path: root.path().to_path_buf(),
                slug: None
            }
        );
        assert_eq!(trusted[1].slug.as_deref(), Some("other"));
    }

    #[test]
    fn a_left_behind_entry_is_recognized_by_its_folder_name_too() {
        let root = project();
        let dir = TempDir::new().unwrap();
        let file = dir.path().join(FILE);
        fs::write(
            &file,
            "[[root]]\npath = \"/gone/Project.Name\"\nadded = \"2026-11-02\"\n",
        )
        .unwrap();

        renamed(root.path(), dir.path(), "project-name").unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(
            text,
            format!(
                "[[root]]\npath = {}\nadded = \"2026-11-02\"\n",
                quoted(root.path())
            )
        );
    }

    #[test]
    fn entries_that_still_exist_or_name_another_project_stay() {
        let root = project();
        let sibling = project();
        let dir = TempDir::new().unwrap();
        let file = dir.path().join(FILE);
        let before = format!(
            "[[root]]\npath = {}\nslug = \"alpha\"\nadded = \"2026-11-02\"\n\n[[root]]\npath = \"/gone/gamma\"\nadded = \"2026-11-03\"\n",
            quoted(sibling.path())
        );
        fs::write(&file, &before).unwrap();

        renamed(root.path(), dir.path(), "alpha").unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.starts_with(&before), "{text}");
        let trusted = load(&file).unwrap();
        assert_eq!(trusted.len(), 3);
        assert_eq!(trusted[0].slug.as_deref(), Some("alpha"));
        assert_eq!(
            trusted[2],
            TrustedRoot {
                path: root.path().to_path_buf(),
                slug: None
            }
        );
    }

    #[test]
    fn a_trusted_root_only_loses_its_slug_line() {
        let root = project();
        let dir = TempDir::new().unwrap();
        let file = dir.path().join(FILE);
        fs::write(
            &file,
            format!(
                "# mine\n[[root]]\npath = '{}'\nslug = \"old\" # keep this note\nadded = \"2026-11-02\"\n",
                root.path().display()
            ),
        )
        .unwrap();

        renamed(root.path(), dir.path(), "old").unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(
            text,
            format!(
                "# mine\n[[root]]\npath = '{}'\n# keep this note\nadded = \"2026-11-02\"\n",
                root.path().display()
            ),
            "the path line keeps its own spelling"
        );

        renamed(root.path(), dir.path(), "old").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn a_root_trusted_again_by_init_keeps_its_entry_and_the_one_left_behind_goes() {
        let root = project();
        let gamma = project();
        let dir = TempDir::new().unwrap();
        let file = dir.path().join(FILE);
        fs::write(
            &file,
            format!(
                "# roots\n[[root]]\npath = \"/gone/alpha\"\nslug = \"alpha\" # alpha's note\nadded = \"2026-11-02\"\n\n# gamma, still there\n[[root]]\npath = {}\nslug = \"gamma\" # gamma's note\nadded = \"2026-11-03\"\n\n# trusted again by init\n[[root]]\npath = {}\nslug = \"old\" # the renamed folder\nadded = \"2026-12-15\"\n",
                quoted(gamma.path()),
                quoted(root.path())
            ),
        )
        .unwrap();

        renamed(root.path(), dir.path(), "alpha").unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            format!(
                "# roots\n# gamma, still there\n[[root]]\npath = {}\nslug = \"gamma\" # gamma's note\nadded = \"2026-11-03\"\n\n# trusted again by init\n[[root]]\npath = {}\n# the renamed folder\nadded = \"2026-12-15\"\n",
                quoted(gamma.path()),
                quoted(root.path())
            )
        );
        let trusted = load(&file).unwrap();
        assert_eq!(trusted.len(), 2);
        assert_eq!(trusted[1].slug, None);
        assert_eq!(trusted[1].path, root.path());
    }

    #[test]
    fn an_entry_leaves_no_gap_at_the_start_or_the_end_of_the_file() {
        let root = project();
        let dir = TempDir::new().unwrap();
        let file = dir.path().join(FILE);
        let mine = format!(
            "[[root]]\npath = {}\nadded = \"2026-12-15\"\n",
            quoted(root.path())
        );
        let gone = "[[root]]\npath = \"/gone/alpha\"\nadded = \"2026-11-02\"\n";

        // Last entry: the file ends right after the one before it.
        fs::write(&file, format!("{mine}\n{gone}")).unwrap();
        renamed(root.path(), dir.path(), "alpha").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), mine);

        // First entry: the comment above it stays, the gap after it closes.
        fs::write(&file, format!("# roots\n{gone}\n{mine}")).unwrap();
        renamed(root.path(), dir.path(), "alpha").unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            format!("# roots\n{mine}")
        );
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
}

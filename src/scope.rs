//! Pure scope helpers shared by stored-task baselines and the task → files
//! graph.

use specdev_api::task::valid_file_path;

/// Files specdev and the spec workflow write, never part of a task's scope:
/// everything under `specs/`, and the root `CHANGELOG.md`.
pub(crate) fn specdev_owned(path: &str) -> bool {
    path.starts_with("specs/") || path == crate::changelog::CHANGELOG
}

/// Whether a scope entry covers `path`: a glob match (`*` stays inside a
/// directory, `**` crosses), or for a plain entry the path itself or
/// anything under it.
pub(crate) fn covers(entry: &str, path: &str) -> bool {
    let entry = entry.strip_prefix("./").unwrap_or(entry);
    if !entry.contains(['*', '?', '[']) {
        let entry = entry.trim_end_matches('/');
        return path == entry
            || path
                .strip_prefix(entry)
                .is_some_and(|rest| rest.starts_with('/'));
    }
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    glob::Pattern::new(entry).is_ok_and(|p| p.matches_with(path, options))
}

/// The files a task's scope plans to change, given the repo's files: every
/// one an entry covers, plus each plain entry that covers none of them, kept
/// as a path of its own because the task plans to create it. A glob that
/// matches nothing names no file. Sorted, deduped, and every one spelled so
/// the store takes it ([`valid_file_path`]).
pub(crate) fn files(scope: &[String], repo: &[String]) -> Vec<String> {
    let mut files = Vec::new();
    for entry in scope {
        let mut matched = false;
        for path in repo {
            if covers(entry, path) && valid_file_path(path) {
                matched = true;
                files.push(path.clone());
            }
        }
        if !matched && let Some(path) = literal(entry) {
            files.push(path);
        }
    }
    files.sort();
    files.dedup();
    files
}

/// A plain scope entry as a file path: no `./` prefix and no trailing slash.
/// `None` for a glob or for a spelling that can't name a file in the store.
fn literal(entry: &str) -> Option<String> {
    let entry = entry.strip_prefix("./").unwrap_or(entry);
    if entry.contains(['*', '?', '[']) {
        return None;
    }
    let entry = entry.trim_end_matches('/');
    valid_file_path(entry).then(|| entry.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_entries_cover_paths() {
        for (entry, path) in [
            ("src/a.rs", "src/a.rs"),
            ("./src/a.rs", "src/a.rs"),
            ("src/*.rs", "src/a.rs"),
            ("src/**/*.rs", "src/stored/state.rs"),
            ("src/**/*.rs", "src/a.rs"),
            ("src/stored", "src/stored/state.rs"),
            ("src/stored/", "src/stored/state.rs"),
            ("Cargo.lock", "Cargo.lock"),
        ] {
            assert!(covers(entry, path), "{entry} should cover {path}");
        }
        for (entry, path) in [
            ("src/a.rs", "src/a.rs.bak"),
            ("src/*.rs", "src/stored/state.rs"),
            ("src/stored", "src/stored.rs"),
            ("src/stored", "src/storedx/a.rs"),
            ("src/[", "src/["),
        ] {
            assert!(!covers(entry, path), "{entry} should not cover {path}");
        }
    }

    #[test]
    fn specdev_owned_paths() {
        assert!(specdev_owned("specs/ctx.md"));
        assert!(specdev_owned("CHANGELOG.md"));
        assert!(!specdev_owned("src/main.rs"));
        assert!(!specdev_owned("CHANGELOG.md.bak"));
    }

    #[test]
    fn scope_entries_resolve_to_the_files_they_cover() {
        let strings = |items: &[&str]| {
            items.iter().map(|s| s.to_string()).collect::<Vec<_>>()
        };
        let repo = strings(&["docs/x.md", "src/a.rs", "src/b.rs", "src/sub/c.rs"]);

        assert_eq!(
            files(&strings(&["src", "docs/*.md"]), &repo),
            strings(&["docs/x.md", "src/a.rs", "src/b.rs", "src/sub/c.rs"])
        );
        // A plain entry that covers nothing is a file the task plans to
        // create: kept as a path, without `./` or a trailing slash.
        assert_eq!(
            files(&strings(&["./src/new.rs", "tests/cli/", "src/*.rs"]), &repo),
            strings(&["src/a.rs", "src/b.rs", "src/new.rs", "tests/cli"])
        );
        // A glob that matches nothing names no file, and a file two entries
        // cover is listed once.
        assert_eq!(
            files(&strings(&["src", "src/a.rs", "nope/*.rs"]), &repo),
            strings(&["src/a.rs", "src/b.rs", "src/sub/c.rs"])
        );
        // A spelling the store would refuse is left out, not sent.
        assert_eq!(
            files(
                &strings(&["../outside.rs", "/abs.rs", "./", "src/./a.rs"]),
                &repo
            ),
            Vec::<String>::new()
        );
        let overlong = format!("a/{}.rs", "b".repeat(1024));
        assert!(files(&[overlong], &repo).is_empty());
        assert!(files(&[], &repo).is_empty());
    }
}

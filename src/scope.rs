//! Pure scope helpers shared by stored-task baselines and future store checks.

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
}

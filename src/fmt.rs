//! `specdev fmt`: normalizes spec Markdown with targeted splices — unwraps
//! hard-wrapped paragraphs, turns `*`/`+` bullets into `-`, and puts blank
//! lines around `#` headings — keeping every other byte. Where those things
//! are comes from `md::fmt_facts`; nothing here parses Markdown.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::Error;
use crate::diag::Diagnostic;
use crate::md;
use crate::output::{self, Format, Report};

pub fn run(
    root: &Path,
    files: &[PathBuf],
    check: bool,
    format: Format,
) -> Result<(), Error> {
    let allowed = default_files(root)?;
    let targets = resolve_targets(root, files, &allowed)?;
    if check {
        let mut report = FmtCheckReport {
            would_change: Vec::new(),
            unchanged: 0,
        };
        for path in targets {
            let content = read(&path)?;
            if normalize(&content) == content {
                report.unchanged += 1;
            } else {
                report.would_change.push(path.display().to_string());
            }
        }
        output::emit(&report, format)?;
        return match report.would_change.len() {
            0 => Ok(()),
            n => Err(Error::CheckFailed(n)),
        };
    }
    let mut report = FmtReport {
        changed: Vec::new(),
        unchanged: 0,
    };
    for path in targets {
        let content = read(&path)?;
        let normalized = normalize(&content);
        if normalized == content {
            report.unchanged += 1;
        } else {
            crate::lock::write_atomic(&path, normalized)?;
            report.changed.push(path.display().to_string());
        }
    }
    output::emit(&report, format)
}

/// Explicit paths may only narrow the default set: every target must be one
/// of `default_files`. Anything else (`README.md`, ignored generated files)
/// is refused before a single read or write.
fn resolve_targets(
    root: &Path,
    files: &[PathBuf],
    allowed: &[PathBuf],
) -> Result<Vec<PathBuf>, Error> {
    if files.is_empty() {
        return Ok(allowed.to_vec());
    }
    let allowed: HashSet<PathBuf> = allowed
        .iter()
        .filter_map(|p| p.canonicalize().ok())
        .collect();
    let mut targets = Vec::new();
    let mut rejected = Vec::new();
    for file in files {
        let path = root.join(file);
        if path.canonicalize().is_ok_and(|c| allowed.contains(&c)) {
            targets.push(path);
        } else {
            rejected.push(file.display().to_string());
        }
    }
    if rejected.is_empty() {
        targets.sort();
        Ok(targets)
    } else {
        Err(Error::Usage(format!(
            "fmt covers only Markdown under specs/ and open tracks; not {}",
            rejected.join(", ")
        )))
    }
}

/// Markdown under `specs/` (no generated `_` files, nested tracks, or legacy
/// tasks) and the open tracks `specs/tracks/*.md`.
pub fn default_files(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let specs = root.join("specs");
    if !specs.is_dir() {
        return Err(Error::Usage(
            "No specs/ directory found. Run `specdev init` first.".to_string(),
        ));
    }
    let mut files = markdown_files(&specs)?;
    files.extend(crate::track::files(root)?);
    Ok(files)
}

/// The Markdown files and directories found by the recursive specs walker.
#[derive(Debug)]
pub struct MarkdownListing {
    pub files: Vec<PathBuf>,
    pub directories: Vec<PathBuf>,
}

/// Markdown files under `dir`, sorted by relative path, and every directory
/// visited. `dir` is expected to be `specs/`: its `tracks/` and legacy `tasks/`
/// children are left to their own handling, hidden and `_`-prefixed entries
/// are ignored, symlinked directories are not followed, and traversal stops
/// below three folder levels.
pub fn markdown_listing(dir: &Path) -> Result<MarkdownListing, Error> {
    let mut listing = MarkdownListing {
        files: Vec::new(),
        directories: Vec::new(),
    };
    walk_markdown(dir, 0, &mut listing)?;
    listing.files.sort();
    listing.directories.sort();
    Ok(listing)
}

/// The recursive specs walker's Markdown files, without its directory stamps.
pub fn markdown_files(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    Ok(markdown_listing(dir)?.files)
}

fn walk_markdown(
    dir: &Path,
    depth: usize,
    listing: &mut MarkdownListing,
) -> Result<(), Error> {
    listing.directories.push(dir.to_path_buf());
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if ignored_name(&name) {
            continue;
        }
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() && fs::metadata(&path).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        if file_type.is_dir() {
            let reserved = depth == 0 && (name == "tracks" || name == "tasks");
            if depth < 3 && !reserved {
                walk_markdown(&path, depth + 1, listing)?;
            }
        } else if path.is_file()
            && path.extension().is_some_and(|extension| extension == "md")
        {
            listing.files.push(path);
        }
    }
    Ok(())
}

fn ignored_name(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    name.starts_with('.') || name.starts_with('_')
}

fn read(path: &Path) -> Result<String, Error> {
    fs::read_to_string(path)
        .map_err(|e| Error::Usage(format!("{}: {e}", path.display())))
}

/// `unformatted` warnings for `check`, over the same files `fmt` covers.
pub fn unformatted(root: &Path) -> Result<Vec<Diagnostic>, Error> {
    let mut diags = Vec::new();
    for path in default_files(root)? {
        let content = read(&path)?;
        if normalize(&content) != content {
            diags.push(Diagnostic::warning(
                &path,
                None,
                "unformatted",
                "hard-wrapped paragraphs, `*`/`+` bullets, or headings without blank lines around them; run `specdev fmt`",
            ));
        }
    }
    Ok(diags)
}

/// The three normalizations. Idempotent: `normalize(normalize(x)) == normalize(x)`.
pub fn normalize(content: &str) -> String {
    let facts = md::fmt_facts(content);
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();

    for &(line, column) in &facts.bullets {
        if let Some(text) = lines.get_mut(line - 1) {
            let at = column - 1;
            if matches!(text.as_bytes().get(at), Some(b'*' | b'+')) {
                text.replace_range(at..=at, "-");
            }
        }
    }

    // `join_next[i]`: line i+1 (1-based) continues on the next line.
    let mut join_next = vec![false; lines.len()];
    for paragraph in facts.paragraphs.iter().filter(|p| !p.quoted) {
        for line in *paragraph.lines.start()..*paragraph.lines.end() {
            let keep_break = paragraph.hard_breaks.contains(&line)
                || is_remark(&lines[line - 1])
                || is_remark(&lines[line]);
            join_next[line - 1] = !keep_break;
        }
    }

    let headings: HashSet<usize> = facts.atx_headings.iter().copied().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let number = i + 1;
        if headings.contains(&number) {
            let after_frontmatter = facts.frontmatter_end == Some(number - 1);
            if !after_frontmatter
                && out.last().is_some_and(|l| !l.trim().is_empty())
            {
                out.push(String::new());
            }
            out.push(lines[i].clone());
            if lines.get(i + 1).is_some_and(|l| !l.trim().is_empty()) {
                out.push(String::new());
            }
            i += 1;
            continue;
        }
        let mut line = lines[i].clone();
        while join_next[i] {
            line = format!("{} {}", line.trim_end(), lines[i + 1].trim_start());
            i += 1;
        }
        out.push(line);
        i += 1;
    }

    let mut result = out.join("\n");
    if content.ends_with('\n') {
        result.push('\n');
    }
    result
}

/// `^^^` (human) and `&&&` (agent) remark lines always stay on their own line.
fn is_remark(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("^^^") || line.starts_with("&&&")
}

#[derive(Serialize)]
struct FmtReport {
    changed: Vec<String>,
    unchanged: usize,
}

impl Report for FmtReport {
    fn text(&self) -> String {
        if self.changed.is_empty() {
            return format!("All {} files already formatted", self.unchanged);
        }
        let mut out = Vec::<String>::new();
        for path in &self.changed {
            out.push(format!("Formatted {path}"));
        }
        out.push(format!(
            "{} formatted, {} already formatted",
            self.changed.len(),
            self.unchanged
        ));
        out.join("\n")
    }
}

#[derive(Serialize)]
struct FmtCheckReport {
    would_change: Vec<String>,
    unchanged: usize,
}

impl Report for FmtCheckReport {
    fn text(&self) -> String {
        if self.would_change.is_empty() {
            return format!("All {} files already formatted", self.unchanged);
        }
        let mut out = Vec::<String>::new();
        for path in &self.would_change {
            out.push(format!("Would reformat {path}"));
        }
        out.push(format!(
            "{} would reformat, {} already formatted",
            self.would_change.len(),
            self.unchanged
        ));
        out.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_paths_must_be_in_the_default_set() {
        let tmp = tempfile::tempdir().unwrap();
        let specs = tmp.path().join("specs");
        fs::create_dir_all(specs.join("archive")).unwrap();
        fs::write(specs.join("ctx.md"), "# Current Task Context\n").unwrap();
        fs::write(specs.join("archive/old.md"), "# old\n").unwrap();
        fs::write(tmp.path().join("README.md"), "# read\n").unwrap();

        let allowed = default_files(tmp.path()).unwrap();
        assert_eq!(
            allowed,
            vec![specs.join("archive/old.md"), specs.join("ctx.md")]
        );

        let ok = resolve_targets(
            tmp.path(),
            &["specs/ctx.md".into(), "specs/archive/old.md".into()],
            &allowed,
        )
        .unwrap();
        assert_eq!(ok, vec![specs.join("archive/old.md"), specs.join("ctx.md")]);

        for bad in ["README.md", "specs/_generated.md"] {
            let err =
                resolve_targets(tmp.path(), &[bad.into()], &allowed).unwrap_err();
            assert!(err.to_string().contains(bad), "{bad}: {err}");
        }
    }

    #[test]
    fn markdown_listing_is_recursive_and_sorted_by_relative_path() {
        let tmp = tempfile::tempdir().unwrap();
        let specs = tmp.path().join("specs");
        for path in [
            "zebra.md",
            "research/latency.md",
            "alpha/deep/measurement.md",
            "alpha/notes.md",
            "beta/notes.md",
        ] {
            let path = specs.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "# Notes\n").unwrap();
        }

        let listing = markdown_listing(&specs).unwrap();
        assert_eq!(
            listing.files,
            vec![
                specs.join("alpha/deep/measurement.md"),
                specs.join("alpha/notes.md"),
                specs.join("beta/notes.md"),
                specs.join("research/latency.md"),
                specs.join("zebra.md"),
            ]
        );
        assert_eq!(
            listing.directories,
            vec![
                specs.clone(),
                specs.join("alpha"),
                specs.join("alpha/deep"),
                specs.join("beta"),
                specs.join("research"),
            ]
        );
    }

    #[test]
    fn markdown_listing_skips_reserved_hidden_generated_deep_and_symlinked_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let specs = tmp.path().join("specs");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("escape.md"), "# Outside\n").unwrap();
        for path in [
            "ctx.md",
            "tracks/open.md",
            "tasks/legacy.md",
            ".hidden.md",
            ".hidden/note.md",
            "_generated.md",
            "_drafts/note.md",
            "one/two/three/allowed.md",
            "one/two/three/four/too-deep.md",
        ] {
            let path = specs.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "# Notes\n").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, specs.join("linked")).unwrap();

        let listing = markdown_listing(&specs).unwrap();
        assert_eq!(
            listing.files,
            vec![specs.join("ctx.md"), specs.join("one/two/three/allowed.md")]
        );
        assert_eq!(
            listing.directories,
            vec![
                specs.clone(),
                specs.join("one"),
                specs.join("one/two"),
                specs.join("one/two/three"),
            ]
        );

        // Tracks are absent from the walker, then added exactly once by the
        // default set's dedicated track listing.
        let defaults = default_files(tmp.path()).unwrap();
        assert_eq!(
            defaults,
            vec![
                specs.join("ctx.md"),
                specs.join("one/two/three/allowed.md"),
                specs.join("tracks/open.md"),
            ]
        );
    }

    #[test]
    fn relative_and_absolute_spelling_of_the_same_file_is_accepted() {
        let tmp = tempfile::tempdir().unwrap();
        let specs = tmp.path().join("specs");
        fs::create_dir_all(&specs).unwrap();
        fs::write(specs.join("ctx.md"), "# Current Task Context\n").unwrap();
        let allowed = default_files(tmp.path()).unwrap();
        let absolute = specs.join("ctx.md");
        let ok = resolve_targets(tmp.path(), &[absolute], &allowed).unwrap();
        assert_eq!(ok.len(), 1);
    }

    /// `normalize`, checked to be idempotent on every input.
    fn fmt(input: &str) -> String {
        let once = normalize(input);
        assert_eq!(normalize(&once), once, "not idempotent for {input:?}");
        once
    }

    #[test]
    fn unwraps_paragraphs_and_list_items() {
        assert_eq!(
            fmt("# T\n\nOne sentence\nwrapped here.\n"),
            "# T\n\nOne sentence wrapped here.\n"
        );
        assert_eq!(
            fmt("- a bullet that\n  wraps\n- next\n"),
            "- a bullet that wraps\n- next\n"
        );
    }

    #[test]
    fn keeps_hard_breaks_remarks_and_quotes() {
        let hard = "line one  \nline two\n";
        assert_eq!(fmt(hard), hard);
        let backslash = "line one\\\nline two\n";
        assert_eq!(fmt(backslash), backslash);
        let remarks = "Plan text\nmore text\n^^^ why?\n&&& because\n";
        assert_eq!(fmt(remarks), "Plan text more text\n^^^ why?\n&&& because\n");
        let quote = "> quoted\n> wrapped\n";
        assert_eq!(fmt(quote), quote);
    }

    #[test]
    fn bullets_become_dashes() {
        assert_eq!(fmt("* a\n* b\n  + nested\n"), "- a\n- b\n  - nested\n");
        let rule = "text\n\n***\n";
        assert_eq!(fmt(rule), rule, "a thematic break is not a list");
    }

    #[test]
    fn blank_lines_around_headings() {
        assert_eq!(
            fmt("# A\ntext\n## B\n- x\n"),
            "# A\n\ntext\n\n## B\n\n- x\n"
        );
        let frontmatter = "---\nid: x\n---\n# Task: x\n\n## Plan\n";
        assert_eq!(fmt(frontmatter), frontmatter);
        let setext = "Title\n=====\ntext\n";
        assert_eq!(fmt(setext), setext);
    }

    #[test]
    fn leaves_code_tables_html_and_links_alone() {
        let content = "\
# T

```
wrapped
* code
# not a heading
```

| a | b |
|---|---|
| 1 | 2 |

<!-- comment
## inside -->

A [link](https://example.com) and *emphasis* stay as written.
";
        assert_eq!(fmt(content), content);
    }

    #[test]
    fn no_trailing_newline_is_preserved() {
        assert_eq!(fmt("a\nb"), "a b");
    }
}

//! One open file in the viewer: parsed blocks, which of them may carry a
//! `^^^` remark, and the write-back that inserts one. Stored tasks use a
//! synthetic document as their identity; their dedicated view owns the body.

use std::fs;
use std::path::{Path, PathBuf};

use specdev_api::task::Task as StoredTask;

use crate::md::{self, DocKind, Marker};

use super::browser::task_path;

/// What a file is, from its location — decides the write-back path and the
/// read-only rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// `specs/*.md` and anything outside tracks: plain write.
    Spec,
    /// `specs/tracks/*.md`: plain write; `## Checkpoints` read-only.
    Track,
    /// A stored task with a synthetic path, edited through the store worker.
    Task,
}

impl FileKind {
    fn of(path: &Path) -> Self {
        let is_track = path.parent().is_some_and(|d| d.ends_with("specs/tracks"));
        if is_track { Self::Track } else { Self::Spec }
    }
}

/// A block plus its commentability.
#[derive(Debug, Clone)]
pub struct VBlock {
    pub md: md::DocBlock,
    pub commentable: bool,
    pub reason: &'static str,
}

#[derive(Debug, Clone)]
pub struct Doc {
    pub path: PathBuf,
    pub kind: FileKind,
    pub lines: Vec<String>,
    pub blocks: Vec<VBlock>,
    /// (mtime ns, size) at load, for the live-reload check.
    pub stamp: (u128, u64),
}

/// Where a comment may not go, with the reason shown in the notice bar.
const READ_ONLY_TASK: &str = "stored tasks are edited through the task store";
const READ_ONLY_FRONTMATTER: &str = "frontmatter is specdev-owned";
const READ_ONLY_MARKER: &str = "remarks attach to content, not to markers";
const READ_ONLY_CODE: &str = "remarks inside code blocks are ignored by scan";
const READ_ONLY_REGION: &str = "specdev-written section";

impl Doc {
    pub fn open(path: &Path) -> Result<Self, String> {
        let content = fs::read_to_string(path).map_err(|e| format!("{}", e))?;
        Self::from_content(path, &content)
    }

    pub fn from_content(path: &Path, content: &str) -> Result<Self, String> {
        Ok(Self::from_content_kind(path, content, FileKind::of(path)))
    }

    /// A synthetic identity for a stored task. The dedicated stored-task view
    /// renders its body; this marker is never written as a Markdown file.
    pub(crate) fn from_task(task: &StoredTask) -> Self {
        Self::from_content_kind(
            &task_path(&task.id),
            &task_markdown(task),
            FileKind::Task,
        )
    }

    fn from_content_kind(path: &Path, content: &str, kind: FileKind) -> Self {
        let outline = md::outline(content);
        let read_only_from = match kind {
            FileKind::Track => section_heading_line(&outline, "Checkpoints"),
            _ => None,
        };
        let blocks = md::blocks(content)
            .into_iter()
            .map(|md| {
                let (commentable, reason) = block_rules(&md, kind, read_only_from);
                VBlock {
                    md,
                    commentable,
                    reason,
                }
            })
            .collect();
        let meta = fs::metadata(path).ok();
        let stamp = stamp_of(&meta);
        Self {
            path: path.to_path_buf(),
            kind,
            lines: content.lines().map(str::to_string).collect(),
            blocks,
            stamp,
        }
    }

    /// The text a block is quoted by in the composer: its first non-blank
    /// line, trimmed.
    pub fn quote(&self, block: usize) -> String {
        self.blocks[block]
            .md
            .lines
            .clone()
            .map(|line| self.lines[line - 1].trim())
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .to_string()
    }

    /// The list item `item` of `block`, when the block is a list.
    pub fn item(&self, block: usize, item: usize) -> Option<&md::ListItemInfo> {
        match &self.blocks.get(block)?.md.kind {
            DocKind::List { items } => items.get(item),
            _ => None,
        }
    }

    /// Source span a comment aims at: one list item, or the whole block.
    pub fn target_span(
        &self,
        block: usize,
        item: Option<usize>,
    ) -> std::ops::RangeInclusive<usize> {
        match item.and_then(|i| self.item(block, i)) {
            Some(it) => it.line..=it.end,
            None => self.blocks[block].md.lines.clone(),
        }
    }

    /// The composer's quote for a target: the item's text, else the block's
    /// first line.
    pub fn target_quote(&self, block: usize, item: Option<usize>) -> String {
        match item.and_then(|i| self.item(block, i)) {
            Some(it) => it.text.clone(),
            None => self.quote(block),
        }
    }

    /// Insert `^^^ <text>` as the last line of the target's dialogue and
    /// return the new file content. A list item gets an indented continuation
    /// line under its own lines, markers included (the list stays tight); a
    /// block gets a blank-padded line after itself, or after its last marker
    /// when a `^^^`/`&&&` run follows it, so a follow-up lands below the
    /// latest answer. Refuses read-only targets without touching anything.
    pub fn insert_remark(
        &self,
        block: usize,
        item: Option<usize>,
        text: &str,
    ) -> Result<String, String> {
        let vb = &self.blocks[block];
        if !vb.commentable {
            return Err(vb.reason.to_string());
        }
        let text = text.trim();
        if text.is_empty() {
            return Err("empty comment".to_string());
        }
        // Markers are one line: strip what would break them.
        let text = text.replace(['\n', '\r'], " ");
        let (line, after, pad) = match item {
            Some(i) => {
                let it = self.item(block, i).ok_or("list item vanished")?;
                (
                    format!("{}^^^ {text}", " ".repeat(it.indent)),
                    it.end,
                    false,
                )
            }
            None => {
                let after = self
                    .remarks_of(block, None)
                    .last()
                    .map_or(*vb.md.lines.end(), |&(line, _)| line);
                (format!("^^^ {text}"), after, true)
            }
        };
        self.edit_at(after, |lines, at| {
            insert_lines(lines.iter().map(String::as_str), at, &line, pad)
        })
    }

    /// The marker lines that belong to a target: an item's own `^^^`/`&&&`
    /// lines, the run of marker blocks right after a content block, or a
    /// `^^^` block itself. Empty for read-only targets.
    pub fn remarks_of(
        &self,
        block: usize,
        item: Option<usize>,
    ) -> Vec<(usize, Marker)> {
        let Some(vb) = self.blocks.get(block) else {
            return Vec::new();
        };
        match (item, &vb.md.kind) {
            (Some(i), _) if vb.commentable => self
                .item(block, i)
                .map(|it| it.markers.clone())
                .unwrap_or_default(),
            (Some(_), _) => Vec::new(),
            (
                None,
                DocKind::Paragraph {
                    marker: Some(Marker::Remark),
                },
            ) if vb.reason == READ_ONLY_MARKER => {
                vec![(*vb.md.lines.start(), Marker::Remark)]
            }
            (None, _) if vb.commentable => self.blocks[block + 1..]
                .iter()
                .map_while(|b| match b.md.kind {
                    DocKind::Paragraph { marker: Some(m) } => {
                        Some((*b.md.lines.start(), m))
                    }
                    _ => None,
                })
                .collect(),
            (None, _) => Vec::new(),
        }
    }

    /// The block a remark aimed at `block` attaches to: the block itself,
    /// or on a `^^^`/`&&&` marker block the content block it belongs to,
    /// the nearest block above that isn't a marker. That block's rules
    /// decide, so a marker under a read-only block is read-only too.
    /// `None` when markers run up to the top of the file: there is no
    /// content to attach to.
    pub fn attached_to(&self, block: usize) -> Option<usize> {
        self.blocks.get(block)?;
        (0..=block).rev().find(|&b| {
            !matches!(
                self.blocks[b].md.kind,
                DocKind::Paragraph { marker: Some(_) }
            )
        })
    }

    /// The `^^^` line an edit or delete at the cursor targets: the target's
    /// last remark, answered or not. `None` when there is none (`&&&`
    /// answers and read-only regions included).
    pub fn remark_line(&self, block: usize, item: Option<usize>) -> Option<usize> {
        self.remarks_of(block, item)
            .into_iter()
            .rev()
            .find(|(_, m)| *m == Marker::Remark)
            .map(|(line, _)| line)
    }

    /// The target's open remark: its last marker, when that is a `^^^` no
    /// `&&&` has answered yet. Enter reopens it; `c` still adds a new line.
    pub fn open_remark(&self, block: usize, item: Option<usize>) -> Option<usize> {
        match self.remarks_of(block, item).last() {
            Some(&(line, Marker::Remark)) => Some(line),
            _ => None,
        }
    }

    /// Refuse unless 1-based `line` is an editable remark that still reads
    /// `original`.
    fn check_remark(&self, line: usize, original: &str) -> Result<(), String> {
        let editable = (0..self.blocks.len())
            .filter(|b| {
                !matches!(
                    self.blocks[*b].md.kind,
                    DocKind::Paragraph { marker: Some(_) }
                )
            })
            .any(|b| {
                self.remark_line(b, None) == Some(line)
                    || match &self.blocks[b].md.kind {
                        DocKind::List { items } => (0..items.len())
                            .any(|i| self.remark_line(b, Some(i)) == Some(line)),
                        _ => false,
                    }
            });
        let current = line.checked_sub(1).and_then(|i| self.lines.get(i));
        if !editable || current.is_none_or(|c| c != original) {
            return Err("remark changed on disk".to_string());
        }
        Ok(())
    }

    /// Replace the text of the newest unanswered `^^^` remark on 1-based
    /// `line`, keeping its indent and marker, and return the new file content.
    /// Older lines and answered remarks are read-only.
    pub fn replace_remark(
        &self,
        line: usize,
        original: &str,
        text: &str,
    ) -> Result<String, String> {
        self.check_remark(line, original)?;
        let open = (0..self.blocks.len())
            .filter(|b| {
                !matches!(
                    self.blocks[*b].md.kind,
                    DocKind::Paragraph { marker: Some(_) }
                )
            })
            .any(|b| {
                self.open_remark(b, None) == Some(line)
                    || match &self.blocks[b].md.kind {
                        DocKind::List { items } => (0..items.len())
                            .any(|i| self.open_remark(b, Some(i)) == Some(line)),
                        _ => false,
                    }
            });
        if !open {
            return Err("only the newest unanswered remark can be edited".into());
        }
        let text = text.trim().replace(['\n', '\r'], " ");
        if text.is_empty() {
            return Err("empty comment".to_string());
        }
        let indent = &original[..original.len() - original.trim_start().len()];
        let new = format!("{indent}^^^ {text}");
        self.edit_at(line, |lines, at| {
            let mut lines = lines.to_vec();
            lines[at - 1] = new;
            join(&lines)
        })
    }

    /// Delete the `^^^` remark on 1-based `line` and return the new file
    /// content. Refuses an answered remark (the `&&&` would be orphaned)
    /// and, like `replace_remark`, a line that changed on disk.
    pub fn remove_remark(
        &self,
        line: usize,
        original: &str,
    ) -> Result<String, String> {
        self.check_remark(line, original)?;
        let next = self.lines[line..].iter().find(|l| !l.trim().is_empty());
        if next.and_then(|l| Marker::of_line(l)) == Some(Marker::Answer) {
            return Err(
                "answered remarks stay; add a follow-up, or let the agent compress the dialogue"
                    .to_string(),
            );
        }
        let top_level = original.trim_start().len() == original.len();
        self.edit_at(line, |lines, at| {
            let mut lines = lines.to_vec();
            let i = at - 1;
            lines.remove(i);
            // A top-level remark sat between blank lines: keep only one.
            let blank = |l: Option<&String>| l.is_none_or(|l| l.trim().is_empty());
            if top_level
                && blank(i.checked_sub(1).and_then(|p| lines.get(p)))
                && blank(lines.get(i))
            {
                if i < lines.len() {
                    lines.remove(i);
                } else if i > 0 {
                    lines.remove(i - 1);
                }
            }
            join(&lines)
        })
    }

    /// Apply `edit` (lines, 1-based line) at file line `line`.
    fn edit_at(
        &self,
        line: usize,
        edit: impl FnOnce(&[String], usize) -> String,
    ) -> Result<String, String> {
        Ok(edit(&self.lines, line))
    }

    /// Identity of a block for reload anchoring: its source span.
    pub fn anchor(&self, block: usize) -> (usize, usize) {
        (
            *self.blocks[block].md.lines.start(),
            *self.blocks[block].md.lines.end(),
        )
    }

    /// After a reload, land on the block with the same span, else the
    /// nearest block that still starts at or before it.
    pub fn reanchor(&self, anchor: (usize, usize), previous: usize) -> usize {
        if let Some(i) = self
            .blocks
            .iter()
            .position(|b| (b.md.lines.clone()) == (anchor.0..=anchor.1))
        {
            return i;
        }
        self.blocks
            .iter()
            .rposition(|b| *b.md.lines.start() <= anchor.0)
            .unwrap_or(previous.min(self.blocks.len().saturating_sub(1)))
    }
}

fn block_rules(
    block: &md::DocBlock,
    kind: FileKind,
    read_only_from: Option<usize>,
) -> (bool, &'static str) {
    if kind == FileKind::Task {
        return (false, READ_ONLY_TASK);
    }
    if matches!(block.kind, DocKind::FrontMatter) {
        return (false, READ_ONLY_FRONTMATTER);
    }
    if read_only_from.is_some_and(|ro| *block.lines.start() >= ro) {
        return (false, READ_ONLY_REGION);
    }
    match block.kind {
        DocKind::Paragraph {
            marker: Some(Marker::Remark | Marker::Answer),
        } => (false, READ_ONLY_MARKER),
        DocKind::CodeBlock => (false, READ_ONLY_CODE),
        DocKind::Heading { .. }
        | DocKind::Paragraph { marker: None }
        | DocKind::List { .. } => (true, ""),
        _ => (false, READ_ONLY_REGION),
    }
}

/// First line of the `## <name>` section heading itself (read-only from it).
fn section_heading_line(outline: &md::Outline, name: &str) -> Option<usize> {
    outline
        .headings
        .iter()
        .rev()
        .find(|h| h.level == 2 && h.text == name)
        .map(|h| h.line)
}

/// A remark line's text, without its indent and `^^^` marker.
pub fn remark_text(line: &str) -> &str {
    let line = line.trim_start();
    line.strip_prefix("^^^").unwrap_or(line).trim()
}

/// The read-only Markdown view of a stored task. Empty text fields do not
/// invent sections; missing list/assignee metadata stays visible as `-`.
fn task_markdown(task: &StoredTask) -> String {
    let labels = if task.labels.is_empty() {
        "-".to_string()
    } else {
        task.labels.join(", ")
    };
    let assignee = task.assignee.as_deref().unwrap_or("-");
    let status = match task.stage {
        Some(stage) => format!("{}/{}", task.status, stage),
        None => task.status.to_string(),
    };
    let mut content = format!(
        "# {} {}\n\nkind: {} · status: {} · priority: {} · risk: {} · labels: {} · assignee: {} · version: {}\n",
        task.id,
        task.title,
        task.kind,
        status,
        task.priority,
        task.risk,
        labels,
        assignee,
        task.version,
    );
    for (heading, text) in [
        ("Goal", &task.goal),
        ("Plan", &task.plan),
        ("Acceptance", &task.acceptance),
        ("Review", &task.review),
        ("Summary", &task.summary),
    ] {
        if !text.trim().is_empty() {
            content.push_str(&format!("\n## {heading}\n\n{text}\n"));
        }
    }
    content
}

fn join(lines: &[String]) -> String {
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn stamp_of(meta: &Option<fs::Metadata>) -> (u128, u64) {
    meta.as_ref()
        .map(|m| {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            (mtime, m.len())
        })
        .unwrap_or((0, 0))
}

/// Insert one line after 1-based `after_line`. With `pad`, blank lines keep
/// the remark from merging into neighbors; without it (list items) the line
/// is an indented continuation, which fmt and scan both keep on its own.
fn insert_lines<'a>(
    lines: impl Iterator<Item = &'a str>,
    after_line: usize,
    line: &str,
    pad: bool,
) -> String {
    let lines: Vec<&str> = lines.collect();
    let at = after_line; // 0-based insert index: right after line `after_line`
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 3);
    out.extend(lines[..at.min(lines.len())].iter().map(|s| s.to_string()));
    if pad && out.last().is_some_and(|l| !l.trim().is_empty()) {
        out.push(String::new());
    }
    out.push(line.to_string());
    if pad && lines.get(at).is_some_and(|next| !next.trim().is_empty()) {
        out.push(String::new());
    }
    out.extend(lines[at.min(lines.len())..].iter().map(|s| s.to_string()));
    let mut result = out.join("\n");
    result.push('\n');
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_and_track_rules() {
        let track = Doc::from_content(
            Path::new("specs/tracks/t.md"),
            "---\nkey: value\n---\n# Track: t\n\n## Goal\n\ngoal text\n\n## Checkpoints\n\n- 2026-11-17 x\n",
        )
        .unwrap();
        let summary: Vec<(bool, &str)> = track
            .blocks
            .iter()
            .map(|b| (b.commentable, b.reason))
            .collect();
        assert_eq!(summary[0], (false, READ_ONLY_FRONTMATTER));
        assert_eq!(summary[1], (true, ""));
        assert_eq!(summary[2], (true, ""));
        assert_eq!(summary[3], (true, ""));
        assert_eq!(summary.last(), Some(&(false, READ_ONLY_REGION)));
    }

    #[test]
    fn plain_insert_pads_blank_lines() {
        let doc =
            Doc::from_content(Path::new("specs/ctx.md"), "# C\n\npara\nnext\n")
                .unwrap();
        let paragraph = 1;
        let out = doc.insert_remark(paragraph, None, "check this").unwrap();
        assert_eq!(out, "# C\n\npara\nnext\n\n^^^ check this\n");

        let doc = Doc::from_content(
            Path::new("specs/ctx.md"),
            "# C\n\npara\n\n## Next\n\n- a\n",
        )
        .unwrap();
        let out = doc.insert_remark(1, None, "q").unwrap();
        assert_eq!(out, "# C\n\npara\n\n^^^ q\n\n## Next\n\n- a\n");
    }

    #[test]
    fn read_only_targets_refuse() {
        let doc = Doc::from_content(
            Path::new("specs/example.md"),
            "---\nkey: value\n---\n# Example\n\npara\n",
        )
        .unwrap();
        assert_eq!(
            doc.insert_remark(0, None, "x"),
            Err(READ_ONLY_FRONTMATTER.to_string())
        );
        assert_eq!(
            doc.insert_remark(2, None, "   "),
            Err("empty comment".to_string())
        );

        let track = Doc::from_content(
            Path::new("specs/tracks/t.md"),
            "# Track: t\n\n## Checkpoints\n\n- old\n",
        )
        .unwrap();
        assert_eq!(
            track.insert_remark(track.blocks.len() - 1, None, "x"),
            Err(READ_ONLY_REGION.to_string())
        );
    }

    #[test]
    fn item_insert_lands_under_the_item_and_keeps_the_list_tight() {
        let doc = Doc::from_content(
            Path::new("specs/ctx.md"),
            "## Plan\n\n- [ ] one\n  ^^^ old\n- [ ] two\n\ntail\n",
        )
        .unwrap();
        let list = 1;
        assert_eq!(doc.target_span(list, Some(0)), 3..=4);
        assert_eq!(doc.target_quote(list, Some(1)), "two");
        // After the item's existing remark, indented to its content.
        let out = doc.insert_remark(list, Some(0), "new").unwrap();
        assert_eq!(
            out,
            "## Plan\n\n- [ ] one\n  ^^^ old\n  ^^^ new\n- [ ] two\n\ntail\n"
        );
        let out = doc.insert_remark(list, Some(1), "q").unwrap();
        assert!(out.contains("- [ ] two\n  ^^^ q\n\ntail\n"), "got:\n{out}");
        // scan sees the inserted remark as open.
        assert_eq!(crate::scan::count_markers(&out), (2, 0));
    }

    #[test]
    fn item_insert_targets_nested_and_loose_items() {
        let doc = Doc::from_content(
            Path::new("specs/ctx.md"),
            "- parent\n  - child\n\n- loose\n",
        )
        .unwrap();
        // The parent's remark goes above its children, not after them.
        let out = doc.insert_remark(0, Some(0), "p").unwrap();
        assert_eq!(out, "- parent\n  ^^^ p\n  - child\n\n- loose\n");
        let out = doc.insert_remark(0, Some(1), "c").unwrap();
        assert_eq!(out, "- parent\n  - child\n    ^^^ c\n\n- loose\n");
        let out = doc.insert_remark(0, Some(2), "l").unwrap();
        assert_eq!(out, "- parent\n  - child\n\n- loose\n  ^^^ l\n");
        // Each inserted remark is read back on the item it was aimed at.
        let again = Doc::from_content(
            Path::new("specs/ctx.md"),
            "- parent\n  ^^^ p\n  - child\n    ^^^ c\n\n- loose\n",
        )
        .unwrap();
        assert_eq!(again.item(0, 0).unwrap().markers.len(), 1);
        assert_eq!(again.item(0, 1).unwrap().markers.len(), 1);
        assert_eq!(again.target_quote(0, Some(0)), "parent");
    }

    #[test]
    fn remarks_are_edited_in_place() {
        let content = "para\n\n^^^ old block\n\n- one\n  ^^^ first\n  ^^^ last\n";
        let doc = Doc::from_content(Path::new("specs/ctx.md"), content).unwrap();
        // Block remark: the block itself; answers are not editable.
        assert_eq!(doc.remark_line(1, None), Some(3));
        // Item remark: the item's last `^^^`.
        assert_eq!(doc.remark_line(2, Some(0)), Some(7));
        assert_eq!(remark_text(&doc.lines[6]), "last");

        let out = doc.replace_remark(3, "^^^ old block", " new ").unwrap();
        assert_eq!(out, content.replace("^^^ old block", "^^^ new"));
        let out = doc.replace_remark(7, "  ^^^ last", "edited").unwrap();
        assert_eq!(out, content.replace("  ^^^ last", "  ^^^ edited"));

        // Stale original, an answer line, or a non-remark line: refused.
        assert!(doc.replace_remark(3, "^^^ older", "x").is_err());
        let answered = Doc::from_content(
            Path::new("specs/ctx.md"),
            "para\n\n^^^ old block\n\n&&& answer\n",
        )
        .unwrap();
        assert!(answered.replace_remark(5, "&&& answer", "x").is_err());
        assert!(doc.replace_remark(1, "para", "x").is_err());
        assert!(doc.replace_remark(3, "^^^ old block", "  ").is_err());

        let answered = Doc::from_content(
            Path::new("specs/ctx.md"),
            "para\n\n^^^ old\n\n^^^ newer\n\n&&& answer\n",
        )
        .unwrap();
        assert!(answered.replace_remark(3, "^^^ old", "x").is_err());
        assert!(
            answered
                .replace_remark(5, "^^^ newer", "x")
                .unwrap_err()
                .contains("newest unanswered")
        );
    }

    #[test]
    fn remarks_belong_to_the_target_above_them() {
        let content = "para\n\n^^^ q\n\n&&& a\n\n^^^ follow-up\n\n- one\n  ^^^ x\n  ^^^ y\n  ^^^ z\n- two\n\n^^^ on the list\n\nlast\n";
        let doc = Doc::from_content(Path::new("specs/ctx.md"), content).unwrap();
        // The paragraph owns the marker run below it; its open remark is last.
        assert_eq!(
            doc.remarks_of(0, None),
            vec![
                (3, Marker::Remark),
                (5, Marker::Answer),
                (7, Marker::Remark)
            ]
        );
        assert_eq!(doc.open_remark(0, None), Some(7));
        // Three remarks on one item: edit and delete act on the last.
        assert_eq!(doc.remark_line(4, Some(0)), Some(12));
        assert_eq!(doc.open_remark(4, Some(0)), Some(12));
        assert_eq!(doc.remarks_of(4, Some(1)), vec![]);
        // A list block owns the remark after the list, not its items'.
        assert_eq!(doc.remarks_of(4, None), vec![(15, Marker::Remark)]);
        assert_eq!(doc.remarks_of(6, None), vec![]);

        let answered = "para\n\n^^^ q\n&&& a\n";
        let doc = Doc::from_content(Path::new("specs/ctx.md"), answered).unwrap();
        assert_eq!(doc.open_remark(0, None), None);
        assert_eq!(doc.remark_line(0, None), Some(3));
    }

    #[test]
    fn a_marker_block_attaches_to_the_block_above_it() {
        let doc = Doc::from_content(
            Path::new("specs/ctx.md"),
            "# T\n\npara\n\n^^^ q\n\n&&& a\n\n- one\n\n^^^ on the list\n",
        )
        .unwrap();
        // A content block is its own target. Every marker of the dialogue
        // below a block attaches to it, and so does the one after the list.
        let attached: Vec<_> =
            (0..doc.blocks.len()).map(|b| doc.attached_to(b)).collect();
        assert_eq!(
            attached,
            vec![Some(0), Some(1), Some(1), Some(1), Some(4), Some(4)]
        );
        assert_eq!(doc.attached_to(doc.blocks.len()), None);
        // Markers down to the top of the file have no content to attach to.
        let top = Doc::from_content(
            Path::new("specs/ctx.md"),
            "^^^ q\n\n&&& a\n\npara\n",
        )
        .unwrap();
        assert_eq!(
            (top.attached_to(0), top.attached_to(1), top.attached_to(2)),
            (None, None, Some(2))
        );
    }

    #[test]
    fn a_follow_up_lands_after_the_last_marker() {
        // A block's dialogue sits below it as marker blocks: the follow-up
        // goes under the last of them, never between the block and its
        // first remark.
        let spec = |content: &str| {
            Doc::from_content(Path::new("specs/ctx.md"), content).unwrap()
        };
        // As reported: two remarks and an answer under a paragraph, a
        // heading after them.
        let doc = spec("para\n\n^^^ one\n\n^^^ two\n\n&&& a\n\n### Next\n");
        assert_eq!(
            doc.insert_remark(0, None, "follow-up").unwrap(),
            "para\n\n^^^ one\n\n^^^ two\n\n&&& a\n\n^^^ follow-up\n\n### Next\n"
        );
        // Rounds written tight, then a paragraph.
        let doc = spec("para\n\n^^^ q\n&&& a\n\n^^^ q2\n&&& a2\n\nnext\n");
        assert_eq!(
            doc.insert_remark(0, None, "follow-up").unwrap(),
            "para\n\n^^^ q\n&&& a\n\n^^^ q2\n&&& a2\n\n^^^ follow-up\n\nnext\n"
        );
        // A dialogue that ends the file. Read back, the follow-up is the
        // block's open remark, and scan counts it so.
        let doc = spec("para\n\n^^^ q\n\n&&& a\n");
        let out = doc.insert_remark(0, None, "follow-up").unwrap();
        assert_eq!(out, "para\n\n^^^ q\n\n&&& a\n\n^^^ follow-up\n");
        assert_eq!(spec(&out).open_remark(0, None), Some(7));
        assert_eq!(crate::scan::count_markers(&out), (1, 1));

        // The marker blocks themselves still take no remark.
        let doc = spec("para\n\n^^^ q\n\n&&& a\n");
        assert_eq!(
            doc.insert_remark(2, None, "x"),
            Err(READ_ONLY_MARKER.to_string())
        );
    }

    #[test]
    fn removing_a_remark_keeps_the_layout() {
        let content = "para\n\n^^^ gone\n\nnext\n\n- one\n  ^^^ item\n- two\n\n^^^ asked\n\n&&& answered\n";
        let doc = Doc::from_content(Path::new("specs/ctx.md"), content).unwrap();
        // Top-level: one blank line stays between the neighbors.
        assert_eq!(
            doc.remove_remark(3, "^^^ gone").unwrap(),
            content.replace("^^^ gone\n\n", "")
        );
        // Item: the list stays tight.
        assert_eq!(
            doc.remove_remark(8, "  ^^^ item").unwrap(),
            content.replace("  ^^^ item\n", "")
        );
        // Answered, stale, or not a remark: refused.
        assert!(
            doc.remove_remark(11, "^^^ asked")
                .unwrap_err()
                .contains("answered")
        );
        assert!(doc.remove_remark(3, "^^^ older").is_err());
        assert!(doc.remove_remark(1, "para").is_err());
        // Last line of the file: the trailing blank goes too.
        let tail =
            Doc::from_content(Path::new("specs/ctx.md"), "para\n\n^^^ end\n")
                .unwrap();
        assert_eq!(tail.remove_remark(3, "^^^ end").unwrap(), "para\n");
    }

    #[test]
    fn reanchor_after_edit() {
        let doc =
            Doc::from_content(Path::new("specs/ctx.md"), "# C\n\npara\n").unwrap();
        let anchor = doc.anchor(1);
        let edited =
            Doc::from_content(Path::new("specs/ctx.md"), "# C\n\npara\n\n^^^ q\n")
                .unwrap();
        // Same span still exists.
        assert_eq!(edited.reanchor(anchor, 1), 1);
        // Block gone: land on the nearest earlier block (the heading).
        let gone = Doc::from_content(Path::new("specs/ctx.md"), "# C\n").unwrap();
        assert_eq!(gone.reanchor(anchor, 1), 0);
    }
}

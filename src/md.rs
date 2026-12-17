//! Markdown outline built on comrak: headings, task checkboxes, code blocks,
//! and tables, with 1-based source lines. Parse once, then query owned data —
//! callers never touch the comrak arena.

use std::ops::RangeInclusive;

use comrak::nodes::{AstNode, ListType, NodeValue};
use comrak::{Arena, Options, parse_document};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checkbox {
    pub checked: bool,
    pub line: usize,
}

#[derive(Debug, Default)]
pub struct Outline {
    pub headings: Vec<Heading>,
    pub checkboxes: Vec<Checkbox>,
    /// Line ranges (1-based, inclusive) covered by code blocks, fences included.
    pub code_blocks: Vec<RangeInclusive<usize>>,
    /// First line of each table.
    pub tables: Vec<usize>,
    /// First line of each code block that draws a box diagram.
    pub diagrams: Vec<usize>,
    pub lines: usize,
}

fn options() -> Options<'static> {
    let mut options = Options::default();
    options.extension.tasklist = true;
    options.extension.table = true;
    options.extension.front_matter_delimiter = Some("---".to_string());
    options
}

pub fn outline(content: &str) -> Outline {
    let arena = Arena::new();
    let root = parse_document(&arena, content, &options());

    let mut out = Outline {
        lines: content.lines().count(),
        ..Default::default()
    };
    for node in root.descendants() {
        let ast = node.data();
        let start = ast.sourcepos.start.line;
        match &ast.value {
            NodeValue::Heading(h) => out.headings.push(Heading {
                level: h.level,
                text: inline_text(node),
                line: start,
            }),
            // Only bullet-list task items count; `1. [x]` is not a task step.
            NodeValue::TaskItem(item) if in_bullet_list(node) => {
                out.checkboxes.push(Checkbox {
                    checked: item.symbol.is_some(),
                    line: start,
                })
            }
            NodeValue::CodeBlock(block) => {
                out.code_blocks.push(start..=ast.sourcepos.end.line);
                if is_diagram(&block.info, &block.literal) {
                    out.diagrams.push(start);
                }
            }
            NodeValue::Table(_) => out.tables.push(start),
            _ => {}
        }
    }
    out
}

impl Outline {
    /// Text of the first non-empty heading.
    pub fn first_heading(&self) -> Option<&str> {
        self.headings
            .iter()
            .map(|h| h.text.as_str())
            .find(|t| !t.is_empty())
    }

    /// Heading counts by level: (h1, h2, h3, h4+).
    pub fn heading_counts(&self) -> (usize, usize, usize, usize) {
        let mut counts = (0, 0, 0, 0);
        for h in &self.headings {
            match h.level {
                1 => counts.0 += 1,
                2 => counts.1 += 1,
                3 => counts.2 += 1,
                _ => counts.3 += 1,
            }
        }
        counts
    }

    /// Task checkboxes: (checked, total).
    pub fn checkbox_counts(&self) -> (usize, usize) {
        count(self.checkboxes.iter())
    }

    /// Task checkboxes inside the `## <name>` section: (checked, total).
    pub fn checkbox_counts_in(&self, name: &str) -> (usize, usize) {
        match self.section(name) {
            Some(range) => {
                count(self.checkboxes.iter().filter(|c| range.contains(&c.line)))
            }
            None => (0, 0),
        }
    }

    /// Lines of the `## <name>` section body: from the line after the heading
    /// to the line before the next heading of level 1 or 2 (or end of file).
    pub fn section(&self, name: &str) -> Option<RangeInclusive<usize>> {
        let idx = self
            .headings
            .iter()
            .position(|h| h.level == 2 && h.text == name)?;
        let start = self.headings[idx].line + 1;
        let end = self.headings[idx + 1..]
            .iter()
            .find(|h| h.level <= 2)
            .map_or(self.lines, |h| h.line - 1);
        Some(start..=end)
    }

    pub fn is_in_code(&self, line: usize) -> bool {
        self.code_blocks.iter().any(|r| r.contains(&line))
    }

    /// Number of `##` sections.
    pub fn sections(&self) -> usize {
        self.headings.iter().filter(|h| h.level == 2).count()
    }

    /// Deepest heading level used (0 without headings).
    pub fn max_depth(&self) -> u8 {
        self.headings.iter().map(|h| h.level).max().unwrap_or(0)
    }
}

/// A paragraph as written: its lines, the lines that end in a hard break,
/// and whether it sits in a blockquote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paragraph {
    pub lines: RangeInclusive<usize>,
    pub hard_breaks: Vec<usize>,
    pub quoted: bool,
}

/// What `fmt` needs to know about a file, all as 1-based source positions.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FmtFacts {
    pub paragraphs: Vec<Paragraph>,
    /// `(line, column)` of every `*` or `+` bullet marker.
    pub bullets: Vec<(usize, usize)>,
    /// Lines of `#`-style headings (setext headings are left alone).
    pub atx_headings: Vec<usize>,
    /// Last line of the frontmatter block, if any.
    pub frontmatter_end: Option<usize>,
}

pub fn fmt_facts(content: &str) -> FmtFacts {
    let arena = Arena::new();
    let root = parse_document(&arena, content, &options());
    let mut facts = FmtFacts::default();
    for node in root.descendants() {
        let ast = node.data();
        let pos = ast.sourcepos;
        match &ast.value {
            NodeValue::Paragraph => {
                let hard_breaks = node
                    .descendants()
                    .filter(|d| matches!(d.data().value, NodeValue::LineBreak))
                    .map(|d| d.data().sourcepos.start.line)
                    .collect();
                let quoted = node
                    .ancestors()
                    .skip(1)
                    .any(|a| matches!(a.data().value, NodeValue::BlockQuote));
                facts.paragraphs.push(Paragraph {
                    lines: pos.start.line..=pos.end.line,
                    hard_breaks,
                    quoted,
                });
            }
            // Items and task items (`* [ ]`) alike: the marker is the first
            // non-blank byte from where the item starts.
            NodeValue::List(list)
                if list.list_type == ListType::Bullet
                    && matches!(list.bullet_char, b'*' | b'+') =>
            {
                for item in node.children() {
                    let start = item.data().sourcepos.start;
                    let Some(text) = content.lines().nth(start.line - 1) else {
                        continue;
                    };
                    let from = start.column - 1;
                    if let Some(offset) = text
                        .get(from..)
                        .and_then(|rest| rest.find(|c: char| !c.is_whitespace()))
                    {
                        facts.bullets.push((start.line, from + offset + 1));
                    }
                }
            }
            NodeValue::Heading(h) if !h.setext => {
                facts.atx_headings.push(pos.start.line)
            }
            NodeValue::FrontMatter(text) => {
                // The literal includes the blank lines after the closing
                // delimiter; the block ends at the last `---`.
                let lines = text.trim_end().lines().count();
                facts.frontmatter_end = Some(pos.start.line + lines - 1);
            }
            _ => {}
        }
    }
    facts
}

/// A `^^^` (human) or `&&&` (agent) standalone marker line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Remark,
    Answer,
}

impl Marker {
    pub fn of_line(line: &str) -> Option<Self> {
        let trimmed = line.trim_start();
        if trimmed.starts_with("^^^") {
            Some(Self::Remark)
        } else if trimmed.starts_with("&&&") {
            Some(Self::Answer)
        } else {
            None
        }
    }
}

/// A run of inline text with its Markdown syntax resolved into flags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineSpan {
    pub text: String,
    pub strong: bool,
    pub emph: bool,
    pub code: bool,
    pub link: bool,
}

/// One row of a list, for viewers: its source span, checkbox state (`None`
/// outside task lists), inline text, and the marker lines attached under it
/// (`  ^^^ …` continuation lines, kept out of `text`). Nested items are rows
/// of their own, right after their parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItemInfo {
    pub line: usize,
    /// Last non-blank source line of the item, before any nested list
    /// (1-based, inclusive).
    pub end: usize,
    /// Column where the item's content starts: the indent a continuation
    /// line needs to stay inside the item.
    pub indent: usize,
    pub checked: Option<bool>,
    pub text: String,
    pub inlines: Vec<InlineSpan>,
    pub markers: Vec<(usize, Marker)>,
    /// Nesting level; top-level items are 0.
    pub depth: usize,
    /// The item's number in an ordered list.
    pub number: Option<usize>,
}

/// A top-level Markdown block with its 1-based source span. Marker lines
/// (`^^^`/`&&&`) are split out of their paragraph into standalone blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocKind {
    FrontMatter,
    Heading {
        level: u8,
    },
    Paragraph {
        marker: Option<Marker>,
    },
    List {
        items: Vec<ListItemInfo>,
    },
    CodeBlock,
    /// Tables, block quotes, thematic breaks, HTML — shown as written,
    /// not comment targets.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocBlock {
    pub kind: DocKind,
    /// 1-based, inclusive.
    pub lines: RangeInclusive<usize>,
    /// Inline text of headings and plain paragraphs; empty for other kinds.
    pub inlines: Vec<InlineSpan>,
}

/// Top-level blocks in source order: the view model for `specdev tui`.
pub fn blocks(content: &str) -> Vec<DocBlock> {
    let arena = Arena::new();
    let root = parse_document(&arena, content, &options());
    let source: Vec<&str> = content.lines().collect();
    let mut out = Vec::new();
    for node in root.children() {
        let ast = node.data();
        let span = ast.sourcepos.start.line..=ast.sourcepos.end.line;
        let block = |kind| DocBlock {
            kind,
            lines: span.clone(),
            inlines: Vec::new(),
        };
        match &ast.value {
            NodeValue::FrontMatter(_) => out.push(block(DocKind::FrontMatter)),
            NodeValue::Heading(h) => out.push(DocBlock {
                inlines: inlines_of(node, &|_| true),
                ..block(DocKind::Heading { level: h.level })
            }),
            NodeValue::Paragraph => {
                split_markers(node, &source, span.clone(), &mut out);
            }
            NodeValue::List(_) => {
                let mut items = Vec::new();
                list_rows(node, &source, 0, &mut items);
                out.push(block(DocKind::List { items }));
            }
            NodeValue::CodeBlock(_) => out.push(block(DocKind::CodeBlock)),
            _ => out.push(block(DocKind::Other)),
        }
    }
    out
}

/// The rows of `list` in source order, each nested list right after the
/// item that holds it.
fn list_rows<'a>(
    list: &'a AstNode<'a>,
    source: &[&str],
    depth: usize,
    out: &mut Vec<ListItemInfo>,
) {
    let first_number = match &list.data().value {
        NodeValue::List(l) if l.list_type == ListType::Ordered => Some(l.start),
        _ => None,
    };
    for (n, item) in list.children().enumerate() {
        let checked = match &item.data().value {
            NodeValue::TaskItem(t) => Some(t.symbol.is_some()),
            _ => None,
        };
        let nested: Vec<_> = item
            .children()
            .filter(|c| matches!(c.data().value, NodeValue::List(_)))
            .collect();
        let pos = item.data().sourcepos;
        let line = pos.start.line;
        let last = nested
            .first()
            .map_or(pos.end.line, |c| c.data().sourcepos.start.line - 1);
        let mut end = last.max(line);
        while end > line && source.get(end - 1).is_none_or(|l| l.trim().is_empty())
        {
            end -= 1;
        }
        let markers: Vec<(usize, Marker)> = (line + 1..=end)
            .filter_map(|n| {
                source
                    .get(n - 1)
                    .and_then(|l| Marker::of_line(l))
                    .map(|m| (n, m))
            })
            .collect();
        let inlines = inlines_of(item, &|n| {
            source
                .get(n - 1)
                .is_none_or(|l| Marker::of_line(l).is_none())
        });
        out.push(ListItemInfo {
            line,
            end,
            indent: source.get(line - 1).map_or(2, |l| item_indent(l)),
            checked,
            text: inlines.iter().map(|s| s.text.as_str()).collect(),
            inlines,
            markers,
            depth,
            number: first_number.map(|first| first + n),
        });
        for child in nested {
            list_rows(child, source, depth + 1, out);
        }
    }
}

/// A paragraph may sit directly against marker lines (`^^^ q\n&&& a` is one
/// paragraph); each marker line becomes its own block so viewers can style
/// and refuse them individually.
fn split_markers<'a>(
    node: &'a AstNode<'a>,
    source: &[&str],
    span: RangeInclusive<usize>,
    out: &mut Vec<DocBlock>,
) {
    let mut run: Option<(usize, usize)> = None; // plain-text run (start, end)
    for line in span.clone() {
        let marker = source.get(line - 1).and_then(|l| Marker::of_line(l));
        match marker {
            Some(marker) => {
                flush_run(node, &mut run, out);
                out.push(DocBlock {
                    kind: DocKind::Paragraph {
                        marker: Some(marker),
                    },
                    lines: line..=line,
                    inlines: Vec::new(),
                });
            }
            None => {
                run = Some(match run {
                    Some((start, _)) => (start, line),
                    None => (line, line),
                });
            }
        }
    }
    flush_run(node, &mut run, out);
}

fn flush_run<'a>(
    node: &'a AstNode<'a>,
    run: &mut Option<(usize, usize)>,
    out: &mut Vec<DocBlock>,
) {
    if let Some((start, end)) = run.take() {
        out.push(DocBlock {
            kind: DocKind::Paragraph { marker: None },
            lines: start..=end,
            inlines: inlines_of(node, &|n| (start..=end).contains(&n)),
        });
    }
}

/// Inline spans under `node`, leaving out what starts on lines `keep`
/// rejects and any nested list. Adjacent spans with the same style merge.
fn inlines_of<'a>(
    node: &'a AstNode<'a>,
    keep: &dyn Fn(usize) -> bool,
) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    push_inlines(node, &InlineSpan::default(), keep, &mut out);
    if let Some(first) = out.first_mut() {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(last) = out.last_mut() {
        last.text = last.text.trim_end().to_string();
    }
    out.retain(|s| !s.text.is_empty());
    out
}

fn push_inlines<'a>(
    node: &'a AstNode<'a>,
    style: &InlineSpan,
    keep: &dyn Fn(usize) -> bool,
    out: &mut Vec<InlineSpan>,
) {
    for child in node.children() {
        let ast = child.data();
        if !keep(ast.sourcepos.start.line) {
            continue;
        }
        let mut inner = style.clone();
        match &ast.value {
            NodeValue::Text(t) => push_span(out, style, t),
            NodeValue::HtmlInline(html) => push_span(out, style, html),
            NodeValue::Code(c) => {
                inner.code = true;
                push_span(out, &inner, &c.literal);
            }
            NodeValue::SoftBreak | NodeValue::LineBreak => {
                push_span(out, style, " ");
            }
            NodeValue::List(_) => {}
            NodeValue::Paragraph => {
                if !out.is_empty() {
                    push_span(out, style, " ");
                }
                push_inlines(child, style, keep, out);
            }
            value => {
                match value {
                    NodeValue::Strong(_) => inner.strong = true,
                    NodeValue::Emph(_) => inner.emph = true,
                    NodeValue::Link(_) | NodeValue::Image(_) => inner.link = true,
                    _ => {}
                }
                push_inlines(child, &inner, keep, out);
            }
        }
    }
}

fn push_span(out: &mut Vec<InlineSpan>, style: &InlineSpan, text: &str) {
    // A dropped marker line leaves two breaks in a row: keep one space.
    if text == " " && out.last().is_some_and(|s| s.text.ends_with(' ')) {
        return;
    }
    match out.last_mut() {
        Some(last)
            if (last.strong, last.emph, last.code, last.link)
                == (style.strong, style.emph, style.code, style.link) =>
        {
            last.text.push_str(text);
        }
        _ => out.push(InlineSpan {
            text: text.to_string(),
            ..style.clone()
        }),
    }
}

/// A plain-text code block (no language, or `text`/`txt`/`ascii`) that draws
/// boxes: box-drawing characters or ASCII box edges. Arrows alone, like the
/// `→` in log examples, don't make a diagram.
fn is_diagram(info: &str, literal: &str) -> bool {
    let lang = info.split_whitespace().next().unwrap_or("");
    if !matches!(lang, "" | "text" | "txt" | "ascii") {
        return false;
    }
    literal
        .chars()
        .any(|c| ('\u{2500}'..='\u{257F}').contains(&c))
        || literal.contains("+--")
        || literal.contains("--+")
}

fn count<'a>(boxes: impl Iterator<Item = &'a Checkbox>) -> (usize, usize) {
    boxes.fold((0, 0), |(done, total), c| {
        (done + usize::from(c.checked), total + 1)
    })
}

fn in_bullet_list<'a>(node: &'a AstNode<'a>) -> bool {
    node.parent().is_some_and(|p| {
        matches!(&p.data().value, NodeValue::List(l) if l.list_type == ListType::Bullet)
    })
}

/// Concatenated text and inline code under `node`.
fn inline_text<'a>(node: &'a AstNode<'a>) -> String {
    let mut text = String::new();
    for d in node.descendants() {
        match &d.data().value {
            NodeValue::Text(t) => text.push_str(t),
            NodeValue::Code(c) => text.push_str(&c.literal),
            _ => {}
        }
    }
    text.trim().to_string()
}

/// Content column of a list item line: leading spaces, the marker (`-`,
/// `*`, `+`, `1.`, `1)`), and the one space after it.
fn item_indent(line: &str) -> usize {
    let lead = line.len() - line.trim_start().len();
    let rest = &line[lead..];
    let marker = match rest.chars().next() {
        Some('-' | '*' | '+') => 1,
        _ => {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            digits + usize::from(rest[digits..].starts_with(['.', ')']))
        }
    };
    lead + marker.max(1) + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_with_levels_and_lines() {
        let o = outline("# A\n\n## B `code`\n\ntext\n### C\n");
        let got: Vec<_> = o
            .headings
            .iter()
            .map(|h| (h.level, h.text.as_str(), h.line))
            .collect();
        assert_eq!(got, vec![(1, "A", 1), (2, "B code", 3), (3, "C", 6)]);
    }

    #[test]
    fn headings_inside_fences_are_ignored() {
        let o = outline("# Real\n\n```md\n# Fake\n## Also fake\n```\n");
        assert_eq!(o.heading_counts(), (1, 0, 0, 0));
        assert_eq!(o.first_heading(), Some("Real"));
    }

    #[test]
    fn checkboxes_inside_fences_are_ignored() {
        let o = outline("- [x] real\n\n```\n- [ ] fake\n- [x] fake\n```\n");
        assert_eq!(o.checkbox_counts(), (1, 1));
    }

    #[test]
    fn ordered_task_items_do_not_count() {
        let o = outline("1. [x] numbered\n");
        assert_eq!(o.checkbox_counts(), (0, 0));
    }

    #[test]
    fn code_block_line_ranges() {
        let o = outline("text\n\n```\na\nb\n```\nafter\n");
        assert_eq!(o.code_blocks, vec![3..=6]);
        assert!(o.is_in_code(4));
        assert!(!o.is_in_code(7));
    }

    #[test]
    fn section_bounds_and_scoped_checkboxes() {
        let content = "\
# Task: t

## Plan
- [x] one
- [ ] two

### Sub
- [x] three

## Acceptance
- [ ] not a plan step
";
        let o = outline(content);
        assert_eq!(o.section("Plan"), Some(4..=9));
        assert_eq!(o.checkbox_counts_in("Plan"), (2, 3));
        assert_eq!(o.checkbox_counts_in("Missing"), (0, 0));
    }

    #[test]
    fn front_matter_is_not_a_heading() {
        let o = outline("---\nid: 0001-x\n---\n# Task: x\n");
        assert_eq!(o.headings.len(), 1);
        assert_eq!(o.headings[0].line, 4);
    }

    #[test]
    fn tables_by_line() {
        let o = outline("intro\n\n| a | b |\n|---|---|\n| 1 | 2 |\n");
        assert_eq!(o.tables, vec![3]);
    }

    #[test]
    fn diagrams_in_plain_code_blocks() {
        let content = "\
```
┌───┐
│ a │
└───┘
```

```text
+---+
| b |
+---+
```

```rust
let s = \"+--\";
```

```
- 2026-10-04 advance ready → in-progress/implement
```
";
        let o = outline(content);
        assert_eq!(o.diagrams, vec![1, 7]);
    }

    #[test]
    fn fmt_facts_positions() {
        // Escapes, not a raw multi-line literal: line 6 must keep its two
        // trailing spaces (a hard break), which editors tend to strip.
        let content = concat!(
            "---\nid: x\n---\n# Title\n",
            "para one\ncontinues  \nafter break\n\n",
            "> quoted\n> more\n\n",
            "* star\n  + plus nested\n- dash\n",
            "Setext\n======\n",
        );
        let f = fmt_facts(content);
        assert_eq!(f.frontmatter_end, Some(3));
        assert_eq!(f.atx_headings, vec![4]);
        let paras: Vec<_> = f
            .paragraphs
            .iter()
            .map(|p| (p.lines.clone(), p.hard_breaks.clone(), p.quoted))
            .collect();
        assert_eq!(paras[0], (5..=7, vec![6], false));
        assert_eq!(paras[1], (9..=10, vec![], true));
        assert_eq!(f.bullets, vec![(12, 1), (13, 3)]);

        let tasks = fmt_facts("* [ ] task item\n * [x] indented\n");
        assert_eq!(tasks.bullets, vec![(1, 1), (2, 2)]);
    }

    #[test]
    fn sections_and_depth() {
        let o = outline("# A\n\n## B\n\n### C\n\n## D\n");
        assert_eq!((o.sections(), o.max_depth()), (2, 3));
        assert_eq!(outline("text\n").max_depth(), 0);
    }

    #[test]
    fn blocks_kinds_and_spans() {
        let content = concat!(
            "---\nid: x\n---\n",
            "# Title\n\npara one\ncontinues\n\n",
            "- [ ] a\n- [x] done\n- plain\n\n",
            "```\ncode\n```\n\n",
            "tail text\n",
        );
        let b = blocks(content);
        let shapes: Vec<_> = b.iter().map(|b| (&b.kind, b.lines.clone())).collect();
        assert_eq!(shapes[0], (&DocKind::FrontMatter, 1..=3));
        assert_eq!(shapes[1], (&DocKind::Heading { level: 1 }, 4..=4));
        assert_eq!(shapes[2], (&DocKind::Paragraph { marker: None }, 6..=7));
        let DocKind::List { items } = &b[3].kind else {
            panic!("expected list");
        };
        assert_eq!(b[3].lines, 9..=11);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].checked, Some(false));
        assert_eq!(items[1].checked, Some(true));
        assert_eq!(items[2].checked, None);
        assert_eq!(items[0].text, "a");
        assert_eq!((items[0].line, items[0].end, items[0].indent), (9, 9, 2));
        assert_eq!(shapes[4], (&DocKind::CodeBlock, 13..=15));
        assert_eq!(shapes[5], (&DocKind::Paragraph { marker: None }, 17..=17));
    }

    #[test]
    fn list_items_carry_their_marker_lines() {
        let content =
            "- [ ] one\n  ^^^ why\n  &&& because\n- [x] two\n\n1. first\n";
        let b = blocks(content);
        let DocKind::List { items } = &b[0].kind else {
            panic!("expected list");
        };
        assert_eq!(items[0].text, "one");
        assert_eq!(items[0].end, 3);
        assert_eq!(
            items[0].markers,
            vec![(2, Marker::Remark), (3, Marker::Answer)]
        );
        assert!(items[1].markers.is_empty());
        let DocKind::List { items } = &b[1].kind else {
            panic!("expected ordered list");
        };
        assert_eq!(items[0].indent, 3);
    }

    #[test]
    fn blocks_split_marker_lines_from_paragraphs() {
        let content = "intro\n^^^ remark\n&&& answer\noutro\n\nplain\n";
        let b = blocks(content);
        let shapes: Vec<_> = b.iter().map(|b| (&b.kind, b.lines.clone())).collect();
        assert_eq!(
            shapes,
            vec![
                (&DocKind::Paragraph { marker: None }, 1..=1),
                (
                    &DocKind::Paragraph {
                        marker: Some(Marker::Remark),
                    },
                    2..=2
                ),
                (
                    &DocKind::Paragraph {
                        marker: Some(Marker::Answer),
                    },
                    3..=3
                ),
                (&DocKind::Paragraph { marker: None }, 4..=4),
                (&DocKind::Paragraph { marker: None }, 6..=6),
            ]
        );
    }

    fn span(text: &str) -> InlineSpan {
        InlineSpan {
            text: text.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn inlines_resolve_styles_and_drop_the_syntax() {
        let b =
            blocks("## A `b`\n\n**Key:** see *this* and `code`, [docs](u.md)\n");
        assert_eq!(
            b[0].inlines,
            vec![
                span("A "),
                InlineSpan {
                    code: true,
                    ..span("b")
                }
            ]
        );
        assert_eq!(
            b[1].inlines,
            vec![
                InlineSpan {
                    strong: true,
                    ..span("Key:")
                },
                span(" see "),
                InlineSpan {
                    emph: true,
                    ..span("this")
                },
                span(" and "),
                InlineSpan {
                    code: true,
                    ..span("code")
                },
                span(", "),
                InlineSpan {
                    link: true,
                    ..span("docs")
                },
            ]
        );
    }

    #[test]
    fn soft_breaks_become_spaces() {
        let b = blocks("one\ntwo\n\n- three\n  four\n");
        assert_eq!(b[0].inlines, vec![span("one two")]);
        let DocKind::List { items } = &b[1].kind else {
            panic!("expected list");
        };
        assert_eq!(items[0].text, "three four");
    }

    #[test]
    fn paragraph_runs_keep_only_their_own_inlines() {
        let b = blocks("**intro**\n^^^ remark\noutro\n");
        assert_eq!(b[0].inlines[0].text, "intro");
        assert_eq!(b[0].inlines.len(), 1);
        assert!(b[1].inlines.is_empty());
        assert_eq!(b[2].inlines, vec![span("outro")]);
    }

    #[test]
    fn ordered_items_carry_their_numbers() {
        let b = blocks("3. three\n4. four\n");
        let DocKind::List { items } = &b[0].kind else {
            panic!("expected list");
        };
        let numbers: Vec<_> = items.iter().map(|i| i.number).collect();
        assert_eq!(numbers, vec![Some(3), Some(4)]);
    }

    #[test]
    fn nested_items_are_rows_after_their_parent() {
        let content = "- parent\n  ^^^ on parent\n  - child\n    ^^^ on child\n    - leaf\n- next\n";
        let b = blocks(content);
        let DocKind::List { items } = &b[0].kind else {
            panic!("expected list");
        };
        let rows: Vec<_> = items
            .iter()
            .map(|i| (i.text.as_str(), i.depth, i.line, i.end, i.indent))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("parent", 0, 1, 2, 2),
                ("child", 1, 3, 4, 4),
                ("leaf", 2, 5, 5, 6),
                ("next", 0, 6, 6, 2),
            ]
        );
        assert_eq!(items[0].markers, vec![(2, Marker::Remark)]);
        assert_eq!(items[1].markers, vec![(4, Marker::Remark)]);
    }

    #[test]
    fn loose_items_end_on_their_own_text() {
        let b = blocks("- one\n\n- two\n  ^^^ why\n\n- three\n");
        let DocKind::List { items } = &b[0].kind else {
            panic!("expected list");
        };
        let spans: Vec<_> = items.iter().map(|i| (i.line, i.end)).collect();
        assert_eq!(spans, vec![(1, 1), (3, 4), (6, 6)]);
        assert_eq!(items[1].text, "two");
    }

    #[test]
    fn markers_inside_code_blocks_stay_code() {
        let content = "```\n^^^ fenced\n```\n";
        let b = blocks(content);
        assert_eq!(b[0].kind, DocKind::CodeBlock);
        assert_eq!(b[0].lines, 1..=3);
    }
}

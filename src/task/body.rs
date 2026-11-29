//! Pure Markdown-body operations for stored tasks: templates, exact-match
//! edits, and checkbox changes located through the shared Markdown outline.

use thiserror::Error;

use crate::md;

/// One ordered `--old`/`--new` replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPair {
    pub old: String,
    pub new: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EditError {
    #[error("edit pair {index}: --old must not be empty")]
    Empty { index: usize },
    #[error(
        "edit pair {index}: --old matched {count} times; expected exactly once"
    )]
    Match { index: usize, count: usize },
}

/// Apply pairs in order. Every old string must match exactly once in the text
/// produced by the preceding pairs.
pub fn apply_edits(body: &str, pairs: &[EditPair]) -> Result<String, EditError> {
    let mut edited = body.to_string();
    for (offset, pair) in pairs.iter().enumerate() {
        let index = offset + 1;
        if pair.old.is_empty() {
            return Err(EditError::Empty { index });
        }
        let count = edited
            .char_indices()
            .filter(|(start, _)| edited[*start..].starts_with(&pair.old))
            .count();
        if count != 1 {
            return Err(EditError::Match { index, count });
        }
        let start = edited.find(&pair.old).expect("one match was counted");
        edited.replace_range(start..start + pair.old.len(), &pair.new);
    }
    Ok(edited)
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("no checkbox {index} in `## {section}`")]
pub struct TickError {
    pub section: String,
    pub index: usize,
}

/// Tick or untick the 1-based checkbox index inside `## <section>`. Only the
/// marker changes; all other source bytes, including line endings, stay intact.
pub fn tick(
    body: &str,
    section: &str,
    index: usize,
    checked: bool,
) -> Result<String, TickError> {
    let missing = || TickError {
        section: section.to_string(),
        index,
    };
    if index == 0 {
        return Err(missing());
    }
    let outline = md::outline(body);
    let Some(range) = outline.section(section) else {
        return Err(missing());
    };
    let Some(checkbox) = outline
        .checkboxes
        .iter()
        .filter(|checkbox| range.contains(&checkbox.line))
        .nth(index - 1)
    else {
        return Err(missing());
    };

    let marker = if checked { "[x]" } else { "[ ]" };
    let mut changed = String::with_capacity(body.len());
    let mut found = false;
    for (offset, line) in body.split_inclusive('\n').enumerate() {
        if offset + 1 == checkbox.line {
            let start = ["[ ]", "[x]", "[X]"]
                .into_iter()
                .find_map(|candidate| line.find(candidate))
                .ok_or_else(missing)?;
            changed.push_str(&line[..start]);
            changed.push_str(marker);
            changed.push_str(&line[start + 3..]);
            found = true;
        } else {
            changed.push_str(line);
        }
    }
    if found { Ok(changed) } else { Err(missing()) }
}

/// The stored-body counterpart of `task new`: no title or frontmatter, just
/// the configured sections and default Acceptance items.
pub fn template(required: &[String], acceptance_default: &[String]) -> String {
    let mut body = String::new();
    for section in required {
        body.push_str(&format!("## {section}\n\n"));
        if section == "Acceptance" && !acceptance_default.is_empty() {
            for item in acceptance_default {
                body.push_str(&format!("- [ ] `{item}`\n"));
            }
            body.push('\n');
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    fn pair(old: &str, new: &str) -> EditPair {
        EditPair {
            old: old.into(),
            new: new.into(),
        }
    }

    #[test]
    fn template_uses_required_order_and_default_acceptance() {
        assert_eq!(
            template(
                &strings(&["Context", "Plan", "Acceptance"]),
                &strings(&["cargo test", "try it"]),
            ),
            "## Context\n\n## Plan\n\n## Acceptance\n\n- [ ] `cargo test`\n- [ ] `try it`\n\n"
        );
        assert_eq!(
            template(&strings(&["Plan", "Acceptance"]), &[]),
            "## Plan\n\n## Acceptance\n\n"
        );
    }

    #[test]
    fn edits_apply_in_order_and_name_the_failing_pair() {
        let pairs = [pair("- [ ] one", "- [x] one"), pair("one", "two")];
        assert_eq!(
            apply_edits("## Plan\n\n- [ ] one\n", &pairs).unwrap(),
            "## Plan\n\n- [x] two\n"
        );
        assert_eq!(
            apply_edits(
                "first\nsame\nsame\n",
                &[pair("first", "ok"), pair("same", "new")],
            )
            .unwrap_err(),
            EditError::Match { index: 2, count: 2 }
        );
        assert_eq!(
            apply_edits("aaa", &[pair("aa", "b")]).unwrap_err(),
            EditError::Match { index: 1, count: 2 }
        );
        assert_eq!(
            apply_edits("body", &[pair("", "insert")]).unwrap_err(),
            EditError::Empty { index: 1 }
        );
    }

    #[test]
    fn tick_selects_the_section_and_index_and_preserves_source_bytes() {
        let body = concat!(
            "## Plan\r\n\r\n",
            "- [ ] first\r\n",
            "- [X] second\r\n",
            "```\r\n- [ ] example only\r\n```\r\n",
            "## Acceptance\r\n\r\n- [ ] other"
        );
        let ticked = tick(body, "Plan", 1, true).unwrap();
        assert_eq!(
            ticked,
            concat!(
                "## Plan\r\n\r\n",
                "- [x] first\r\n",
                "- [X] second\r\n",
                "```\r\n- [ ] example only\r\n```\r\n",
                "## Acceptance\r\n\r\n- [ ] other"
            )
        );
        assert_eq!(
            tick(&ticked, "Plan", 2, false).unwrap(),
            ticked.replace("- [X] second", "- [ ] second")
        );
        assert!(tick(body, "Plan", 3, true).is_err());
        assert!(tick(body, "Plan", 0, true).is_err());
        assert!(tick(body, "Missing", 1, true).is_err());
    }
}

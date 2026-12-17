use specdev_api::task::SectionChange;

use crate::md;

pub(super) fn body_sections_diff(old: &str, new: &str) -> Vec<SectionChange> {
    if old == new {
        return Vec::new();
    }
    let mut old_sections = sections(old);
    let mut changes = Vec::new();
    for (name, new_lines) in sections(new) {
        // Match repeated headings in source order.
        let old_lines = old_sections
            .iter_mut()
            .find(|(old_name, lines)| *old_name == name && !lines.is_empty())
            .map(|(_, lines)| std::mem::take(lines))
            .unwrap_or_default();
        let common = common_lines(&old_lines, &new_lines);
        let added = new_lines.len() - common;
        let removed = old_lines.len() - common;
        if added != 0 || removed != 0 {
            changes.push(SectionChange {
                name,
                added,
                removed,
            });
        }
    }
    changes.extend(
        old_sections
            .into_iter()
            .filter(|(_, lines)| !lines.is_empty())
            .map(|(name, lines)| SectionChange {
                name,
                added: 0,
                removed: lines.len(),
            }),
    );
    changes
}

fn sections(body: &str) -> Vec<(String, Vec<&str>)> {
    let lines: Vec<_> = body.lines().collect();
    let mut sections = Vec::new();
    let mut name = String::new();
    let mut start = 0;
    for heading in md::outline(body).headings {
        let end = heading.line - 1;
        sections.push((name, lines[start..end].to_vec()));
        name = heading.text;
        start = end;
    }
    sections.push((name, lines[start..].to_vec()));
    sections
}

fn common_lines(old: &[&str], new: &[&str]) -> usize {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[prefix..], &new[prefix..]);
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old, new) = (&old[..old.len() - suffix], &new[..new.len() - suffix]);
    // Each row retains the LCS lengths for all prefixes of the new section.
    let mut row = vec![0; new.len() + 1];
    for old_line in old {
        let mut diagonal = 0;
        for (index, new_line) in new.iter().enumerate() {
            let above = row[index + 1];
            row[index + 1] = if old_line == new_line {
                diagonal + 1
            } else {
                above.max(row[index])
            };
            diagonal = above;
        }
    }
    prefix + suffix + row[new.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(name: &str, added: usize, removed: usize) -> SectionChange {
        SectionChange {
            name: name.into(),
            added,
            removed,
        }
    }

    #[test]
    fn changed_section_uses_a_line_subsequence() {
        assert_eq!(
            body_sections_diff(
                "## Plan\nfirst\nsecond\nthird\n## Acceptance\nworks\n",
                "## Plan\nsecond\nfirst\nthird\n## Acceptance\nworks\n",
            ),
            vec![change("Plan", 1, 1)]
        );
    }

    #[test]
    fn added_section_counts_all_its_lines() {
        assert_eq!(
            body_sections_diff(
                "## Plan\nwork\n",
                "## Plan\nwork\n## Review\nready\n"
            ),
            vec![change("Review", 2, 0)]
        );
    }

    #[test]
    fn removed_section_counts_all_its_lines() {
        assert_eq!(
            body_sections_diff(
                "## Review\nready\n## Plan\nwork\n",
                "## Plan\nwork\n"
            ),
            vec![change("Review", 0, 2)]
        );
    }

    #[test]
    fn preamble_is_unnamed_and_fenced_headings_are_text() {
        assert_eq!(
            body_sections_diff(
                "~~~\n## old\n~~~\n## Plan\n",
                "~~~\n## new\n~~~\n## Plan\n"
            ),
            vec![change("", 1, 1)]
        );
    }

    #[test]
    fn identical_bodies_have_no_changes() {
        assert!(
            body_sections_diff("## Plan\nwork\n", "## Plan\nwork\n").is_empty()
        );
    }
}

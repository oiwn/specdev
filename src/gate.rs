//! Pipeline gates over a stored task's Markdown body.
//!
//! These checks are pure: callers supply the body, the requested move, and
//! whether a human approved the draft. Transition legality and the
//! one-task-in-progress rule belong to the server.

use specdev_api::task::{Stage, Status};

use crate::md;
use crate::scan;

const PLAN: &str = "Plan";
const ACCEPTANCE: &str = "Acceptance";
const MANUAL_CHECKS: &str = "Manual checks";
const SUMMARY: &str = "Summary";
const REVIEW: &str = "Review";

/// A task body cannot satisfy a pipeline gate or the stored-body contract.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct GateError {
    pub message: String,
}

impl GateError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// Check the body-dependent gates for a requested task move.
pub fn check_move(
    body: &str,
    from: (Status, Option<Stage>),
    to: (Status, Option<Stage>),
    draft_approved: bool,
) -> Result<(), GateError> {
    if from.0 == Status::Draft && to.0 == Status::Ready {
        if !draft_approved {
            return Err(GateError::new(
                "task has no recorded human approval; `specdev task approve <id> --note \"<their words>\"` first (the human's step, quoting them)",
            ));
        }
        let open = scan::count_markers(body).0;
        if open > 0 {
            return Err(GateError::new(format!(
                "task has {open} open ^^^ remark(s); resolve them and compress the dialogue into the plan before `specdev task advance <id> --to ready`"
            )));
        }
    }
    if from.1 == Some(Stage::Review)
        && to.0 == Status::Approval
        && !has_text(body, REVIEW)
    {
        return Err(GateError::new(format!(
            "task needs a `## {REVIEW}` with your review of the diff against Plan and scope before approval; add it before `specdev task advance <id> --to approval`"
        )));
    }
    match (from.1, to.1) {
        (Some(Stage::Implement), Some(Stage::Verify)) => check_ticked(
            body,
            PLAN,
            "tick them with `specdev task tick <id>` first",
        ),
        (Some(Stage::Verify), Some(Stage::Review)) => check_ticked(
            body,
            ACCEPTANCE,
            "tick them with `specdev task tick <id>` first",
        ),
        _ => Ok(()),
    }
}

/// Check the body-dependent gates for finishing an accepted task.
pub fn check_done(body: &str) -> Result<(), GateError> {
    if md::outline(body).section(MANUAL_CHECKS).is_some() {
        check_ticked(
            body,
            MANUAL_CHECKS,
            "resolve each (agent or user evidence, or a user waiver) and tick them with `specdev task tick <id>` before `specdev task done <id>`",
        )?;
    }
    if summary(body).is_none() {
        return Err(GateError::new(format!(
            "task needs a one-line `## {SUMMARY}` section; add it before `specdev task done <id>` (it becomes the CHANGELOG entry)"
        )));
    }
    Ok(())
}

/// The first prose line of `## Summary`, for the CHANGELOG entry.
///
/// Blank lines, code blocks, sub-headings, and `^^^`/`&&&` remarks are
/// skipped; a `- ` or `* ` list marker is dropped.
pub fn summary(body: &str) -> Option<String> {
    let outline = md::outline(body);
    let range = outline.section(SUMMARY)?;
    body.lines()
        .enumerate()
        .map(|(i, line)| (i + 1, line.trim()))
        .filter(|(n, _)| range.contains(n) && !outline.is_in_code(*n))
        .map(|(_, line)| line)
        .find(|line| {
            !line.is_empty()
                && !line.starts_with('#')
                && !line.starts_with("```")
                && !line.starts_with("^^^")
                && !line.starts_with("&&&")
        })
        .map(|line| {
            line.strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))
                .unwrap_or(line)
                .trim()
                .to_string()
        })
        .filter(|line| !line.is_empty())
}

/// Validate the stored-body contract, returning every problem at once.
///
/// `required` and `known` come from `[task] required_sections` and
/// `optional_sections`. `## Log` has its own error: it is never a valid
/// stored-body section, even if a project lists it as known.
pub fn validate(
    body: &str,
    required: &[String],
    known: &[String],
    max_chars: usize,
) -> Vec<GateError> {
    let outline = md::outline(body);
    let mut errors = Vec::new();
    for section in required {
        if outline.section(section).is_none() {
            errors.push(GateError::new(format!(
                "missing required section `## {section}`; add it with `specdev task edit <id>`"
            )));
        }
    }
    for heading in &outline.headings {
        if heading.level != 2 {
            continue;
        }
        if heading.text == "Log" {
            errors.push(GateError::new(
                "`## Log` is not allowed in a stored task body; history is recorded by `specdev task` commands, so remove the section with `specdev task edit <id>`",
            ));
        } else if !required.contains(&heading.text)
            && !known.contains(&heading.text)
        {
            errors.push(GateError::new(format!(
                "unknown `## {}` section; remove it with `specdev task edit <id>` or add it to `[task] optional_sections` in `specdev.toml`",
                heading.text
            )));
        }
    }
    if md::fmt_facts(body).frontmatter_end.is_some() {
        errors.push(GateError::new(
            "task body starts with YAML frontmatter; remove it with `specdev task edit <id>` (task fields are stored separately)",
        ));
    }
    for heading in &outline.headings {
        if heading.level == 1 && heading.text.starts_with("Task:") {
            errors.push(GateError::new(
                "`# Task:` title lines are not allowed in the body; remove the line with `specdev task edit <id>` (the title is stored separately)",
            ));
        }
    }
    let chars = body.chars().count();
    if chars > max_chars {
        errors.push(GateError::new(format!(
            "task body is {chars} characters, over the {max_chars} character limit; shorten it with `specdev task edit <id>`"
        )));
    }
    errors
}

fn check_ticked(body: &str, section: &str, remedy: &str) -> Result<(), GateError> {
    let (ticked, total) = md::outline(body).checkbox_counts_in(section);
    if ticked < total {
        return Err(GateError::new(format!(
            "{} of {total} `## {section}` items unticked; {remedy}",
            total - ticked
        )));
    }
    Ok(())
}

fn has_text(body: &str, section: &str) -> bool {
    let outline = md::outline(body);
    outline.section(section).is_some_and(|range| {
        body.lines().enumerate().any(|(i, line)| {
            let line = line.trim();
            range.contains(&(i + 1)) && !line.is_empty() && !line.starts_with('#')
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN_DONE: &str = "## Plan\n\n- [x] implement it\n";
    const ACCEPTANCE_DONE: &str = "## Acceptance\n\n- [x] verify it\n";
    const REVIEW_DONE: &str = "## Review\n\nThe diff matches Plan and scope.\n";
    const SUMMARY_DONE: &str = "## Summary\n\nShipped the change.\n";

    fn move_to(
        body: &str,
        from: (Status, Option<Stage>),
        to: (Status, Option<Stage>),
    ) -> Result<(), GateError> {
        check_move(body, from, to, true)
    }

    fn validation_errors(body: &str, max_chars: usize) -> Vec<String> {
        let required = ["Plan", "Acceptance"].map(str::to_string);
        let known = ["Review", "Manual checks", "Summary"].map(str::to_string);
        validate(body, &required, &known, max_chars)
            .into_iter()
            .map(|error| error.to_string())
            .collect()
    }

    #[test]
    fn draft_to_ready_requires_approval_and_no_open_remarks() {
        let from = (Status::Draft, None);
        let to = (Status::Ready, None);
        let error = check_move("", from, to, false).unwrap_err();
        assert!(error.to_string().contains("specdev task approve <id>"));

        let error = move_to("^^^ choose an approach?\n", from, to).unwrap_err();
        assert!(error.to_string().contains("1 open ^^^ remark(s)"));
        assert!(move_to("^^^ choose?\n&&& Chosen.\n", from, to).is_ok());
        assert!(move_to("```\n^^^ example only\n```\n", from, to).is_ok());
    }

    #[test]
    fn implement_to_verify_requires_all_plan_boxes() {
        let from = (Status::InProgress, Some(Stage::Implement));
        let to = (Status::InProgress, Some(Stage::Verify));
        assert!(move_to(PLAN_DONE, from, to).is_ok());

        let body = "## Plan\n\n- [x] one\n- [ ] two\n";
        assert_eq!(
            move_to(body, from, to).unwrap_err().to_string(),
            "1 of 2 `## Plan` items unticked; tick them with `specdev task tick <id>` first"
        );
        let body = "## Plan\n\n```\n- [x] example only\n```\n\n- [ ] real work\n";
        assert_eq!(
            move_to(body, from, to).unwrap_err().to_string(),
            "1 of 1 `## Plan` items unticked; tick them with `specdev task tick <id>` first"
        );
    }

    #[test]
    fn verify_to_review_requires_all_acceptance_boxes() {
        let from = (Status::InProgress, Some(Stage::Verify));
        let to = (Status::InProgress, Some(Stage::Review));
        assert!(move_to(ACCEPTANCE_DONE, from, to).is_ok());

        let body = "## Acceptance\n\n- [ ] cargo test\n- [ ] manual check\n";
        assert_eq!(
            move_to(body, from, to).unwrap_err().to_string(),
            "2 of 2 `## Acceptance` items unticked; tick them with `specdev task tick <id>` first"
        );
    }

    #[test]
    fn review_to_approval_requires_review_prose() {
        let from = (Status::InProgress, Some(Stage::Review));
        let to = (Status::Approval, None);
        assert!(move_to(REVIEW_DONE, from, to).is_ok());
        for body in ["", "## Review\n", "## Review\n\n### Notes\n"] {
            let error = move_to(body, from, to).unwrap_err();
            assert!(error.to_string().contains("needs a `## Review`"));
        }
    }

    #[test]
    fn unrelated_moves_have_no_body_gate() {
        assert!(
            move_to(
                "",
                (Status::Ready, None),
                (Status::InProgress, Some(Stage::Implement)),
            )
            .is_ok()
        );
        assert!(
            move_to(
                "",
                (Status::InProgress, Some(Stage::Fix)),
                (Status::InProgress, Some(Stage::Implement)),
            )
            .is_ok()
        );
    }

    #[test]
    fn done_accepts_optional_manual_checks_and_requires_a_summary() {
        assert!(check_done(SUMMARY_DONE).is_ok());
        assert!(check_done("## Manual checks\n\n## Summary\n\nDone.\n").is_ok());
        assert!(
            check_done(
                "## Manual checks\n\n- [x] checked it\n\n## Summary\n\nDone.\n"
            )
            .is_ok()
        );
        let error =
            check_done("## Manual checks\n\n- [x] checked it\n").unwrap_err();
        assert!(error.to_string().contains("needs a one-line `## Summary`"));
    }

    #[test]
    fn done_requires_real_manual_checks_to_be_ticked() {
        let body = "## Manual checks\n\n```\n- [x] example only\n```\n\n- [ ] try it\n\n## Summary\n\nDone.\n";
        assert_eq!(
            check_done(body).unwrap_err().to_string(),
            "1 of 1 `## Manual checks` items unticked; resolve each (agent or user evidence, or a user waiver) and tick them with `specdev task tick <id>` before `specdev task done <id>`"
        );
    }

    #[test]
    fn summary_takes_the_first_prose_line() {
        assert_eq!(
            summary(SUMMARY_DONE).as_deref(),
            Some("Shipped the change.")
        );
        assert_eq!(
            summary("## Summary\n\n- a bullet\nMore detail.\n").as_deref(),
            Some("a bullet")
        );
        assert_eq!(
            summary("## Summary\n\n```\ncode\n```\n\n^^^ fix?\n\n&&& answer\n\nreal one\n")
                .as_deref(),
            Some("real one")
        );
        assert_eq!(summary("## Summary\n\n### Notes\n"), None);
        assert_eq!(summary("## Plan\n\nNo summary.\n"), None);
    }

    #[test]
    fn validate_accepts_known_sections_and_counts_characters() {
        let body =
            format!("{PLAN_DONE}\n{ACCEPTANCE_DONE}\n{REVIEW_DONE}\nCafé.\n");
        let max = body.chars().count();
        assert!(validation_errors(&body, max).is_empty());
        assert!(body.len() > max);
        assert_eq!(
            validation_errors(&body, max - 1),
            vec![format!(
                "task body is {max} characters, over the {} character limit; shorten it with `specdev task edit <id>`",
                max - 1
            )]
        );
    }

    #[test]
    fn validate_reports_every_problem() {
        let body =
            "---\nid: old\n---\n# Task: Old\n\n## Log\n\n- old\n\n## Surprise\n\n";
        assert_eq!(
            validation_errors(body, 10),
            vec![
                "missing required section `## Plan`; add it with `specdev task edit <id>`".to_string(),
                "missing required section `## Acceptance`; add it with `specdev task edit <id>`".to_string(),
                "`## Log` is not allowed in a stored task body; history is recorded by `specdev task` commands, so remove the section with `specdev task edit <id>`".to_string(),
                "unknown `## Surprise` section; remove it with `specdev task edit <id>` or add it to `[task] optional_sections` in `specdev.toml`".to_string(),
                "task body starts with YAML frontmatter; remove it with `specdev task edit <id>` (task fields are stored separately)".to_string(),
                "`# Task:` title lines are not allowed in the body; remove the line with `specdev task edit <id>` (the title is stored separately)".to_string(),
                format!(
                    "task body is {} characters, over the 10 character limit; shorten it with `specdev task edit <id>`",
                    body.chars().count()
                ),
            ]
        );
    }

    #[test]
    fn validate_ignores_headings_inside_code_blocks() {
        let body = "## Plan\n\n```markdown\n## Log\n# Task: Example\n## Surprise\n```\n\n## Acceptance\n";
        assert!(validation_errors(body, 1_000).is_empty());
    }
}

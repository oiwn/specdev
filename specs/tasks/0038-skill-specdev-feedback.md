---
id: 0038-skill-specdev-feedback
status: draft
scope: [skills/SKILL.md, references/examples.md]
created: 2026-11-09
source: User 2026-11-09: update skills so agents in other projects figure out what to add or fix in specdev and record it in a separate specs/specdev.md file
---
# Task: skill specdev feedback

## Plan

- [ ] Add a short rule to `skills/SKILL.md` (content routing): when an agent in any project hits friction with specdev itself (a missing command, a confusing rule or refusal, a bug, a check that misfires), it appends an entry to that project's `specs/specdev.md`. The agent keeps working inside the rules and never works around the problem by hand-editing state.
- [ ] Entry format: date, workflow (what the agent was doing), what happened, evidence (the command and its output), and suggestion (add, fix, or unclear). The file is created on first use; `specdev init` does not scaffold it. Add one worked example to `references/examples.md`.
- [ ] Keep it out of the agent's normal flow: no entry for project bugs, nothing that duplicates `ideas.md`, and no asking the user to approve each entry.
- [ ] Reinstall the CLI and the local skill; `specdev skill check` reports current.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test --workspace`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `specdev skill check`
- [ ] `specdev check`

## Context

The rule ships in release 0.5, so agents in the operator's other projects collect specdev feedback before the post-release trial 0027, which reads those files. It changes the embedded skill only (`include_str!`); no CLI code. If a later version wants `check` to know the file, that is a separate task.

## Summary

The skill tells agents to record specdev friction, bugs, and missing features in the project's `specs/specdev.md`.

## Log

- 2026-11-09 created: skill specdev feedback
- 2026-11-09 set source User 2026-11-09: update skills so agents in other projects figure out what to add or fix in specdev and record it in a separate specs/specdev.md file
- 2026-11-09 scope add skills/SKILL.md — skill rule and entry format for the per-project specdev feedback file
- 2026-11-09 scope add references/examples.md — skill rule and entry format for the per-project specdev feedback file

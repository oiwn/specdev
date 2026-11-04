---
id: 0020-experimental-skills
status: done
scope: [skills/decide/SKILL.md, skills/code-health/SKILL.md, README.md, src/skill.rs, tests/cli.rs]
created: 2026-11-01
source: session 2026-11-01: experimental agent skills — decide usage discovery, code-health rules discovery
---
# Task: experimental skills

## Plan

- [x] `skills/decide/SKILL.md` (experimental): when a small judgment arises (triage, priority, classify, route, staleness), frame it as state + typed questions and call `specdev decide`; probabilities and confidence always shown, never act silently; zero-shot caveats carried (coarse signals good, rule nuances weak); every use logged with its outcome in the project's notes — the point of the experiment is discovering where the model helps
- [x] `skills/code-health/SKILL.md` (experimental): run `specdev stats` at review/cleanup moments; hotspots are candidates, not verdicts; derive which rules are worth having from the project's own distribution and history; record agreed rules (`[stats.rust]` or spec notes); re-check over time; no gate creep
- [x] Both carry an experimental header (hypotheses under test, expect churn) and install instructions — upgraded 2026-11-01: `specdev skill install [--local]` installs them alongside the core skill (user decision, reversing the manual-copy plan); `skill check` and local drift cover all bundled skills
- [x] README: an Experimental skills section pointing at both

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo test
- [x] cargo clippy --all-features --all-targets -- -D warnings
- [x] specdev check

## Manual checks

- [x] User installs both skills and sees them picked up by their agent — agent: `specdev skill check` reports global decide/code-health up to date; both appear in this session's available-skills catalog.

## Context

User decision 2026-11-01: two experimental skills to try in real projects and learn how they improve the agentic workflow. No `skill install` product changes yet — manual copy only until the experiments prove them. 0019's `specdev decide` is the callable interface the decide skill references.

## Review

Diff vs Plan and scope, judged 2026-11-01, one fix round:

- Scope held: two skill files + README, then `src/skill.rs`/`tests/cli.rs` joined in the fix round when the user reversed the manual-copy decision: `install`/`check`/`local_drift` now iterate a bundled-skills table (core specdev + decide + code-health), each under its own `.agents/skills/<name>/` dir with its own version stamp.
- The decide skill's documented example was run verbatim through the 0019 command before shipping: route → `parser` 0.58, severity 1.34, both low-confidence — an honest calibration demo baked into the skill's own instructions.
- Content grew from the external review (2026-11-01): prose-not-numbers rule, dynamic option sets, and the candidate decision-point menu (approval reading, acceptance verifiability, ctx routing, review consistency, block triage, scope attribution) — recorded in ideas.md with promotion-from-logs as the rule.
- Tests: unit coverage for the table (every skill installs verbatim under its own dir, frontmatter present) and e2e for all three skills local + global, including the new `skill @ location` check output.
- Experimental status is unchanged — bundling makes installation easier, not the skills final; graduation still rides on the usage logs.

## Summary

Two experimental agent skills — `decide` (local decision model at judgment points, every use logged) and `code-health` (stats-driven rules from each project's own evidence) — bundled into `specdev skill install`/`check` with an experiment loop built in.

## Log

- 2026-11-01 created: experimental skills
- 2026-11-01 set source session 2026-11-01: experimental agent skills — decide usage discovery, code-health rules discovery
- 2026-11-01 scope add skills/decide/SKILL.md — two experimental skill files plus a README section
- 2026-11-01 scope add skills/code-health/SKILL.md — two experimental skill files plus a README section
- 2026-11-01 scope add README.md — two experimental skill files plus a README section
- 2026-11-01 draft approved: go on
- 2026-11-01 advance draft → ready
- 2026-11-01 scope approved: skills/decide/SKILL.md, skills/code-health/SKILL.md, README.md
- 2026-11-01 advance ready → in-progress/implement
- 2026-11-01 baseline: src/decide.rs@fb095a31efb0, src/main.rs@6872e78877f7, tests/cli.rs@d2d65f0a0a5b
- 2026-11-01 advance in-progress/implement → in-progress/verify
- 2026-11-01 advance in-progress/verify → in-progress/review
- 2026-11-01 advance in-progress/review → approval
- 2026-11-01 advance approval → in-progress/fix (revision)
- 2026-11-01 scope add src/skill.rs — skill install/check gain the two experimental skills
- 2026-11-01 scope add tests/cli.rs — skill install/check gain the two experimental skills
- 2026-11-01 advance in-progress/fix → in-progress/verify
- 2026-11-01 advance in-progress/verify → in-progress/review
- 2026-11-01 advance in-progress/review → approval
- 2026-11-04 approved: Also need to close as done "0020" and "0021"
- 2026-11-04 advance approval → done

---
id: 0020-experimental-skills
status: approval
scope: [skills/decide/SKILL.md, skills/code-health/SKILL.md, README.md]
created: 2026-11-01
source: session 2026-11-01: experimental agent skills — decide usage discovery, code-health rules discovery
---
# Task: experimental skills

## Plan

- [x] `skills/decide/SKILL.md` (experimental): when a small judgment arises (triage, priority, classify, route, staleness), frame it as state + typed questions and call `specdev decide`; probabilities and confidence always shown, never act silently; zero-shot caveats carried (coarse signals good, rule nuances weak); every use logged with its outcome in the project's notes — the point of the experiment is discovering where the model helps
- [x] `skills/code-health/SKILL.md` (experimental): run `specdev stats` at review/cleanup moments; hotspots are candidates, not verdicts; derive which rules are worth having from the project's own distribution and history; record agreed rules (`[stats.rust]` or spec notes); re-check over time; no gate creep
- [x] Both carry an experimental header (hypotheses under test, expect churn) and manual install instructions (`cp -r skills/<name> ~/.agents/skills/` or per-project `.agents/skills/`)
- [x] README: an Experimental skills section pointing at both

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo test
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check

## Manual checks

- [ ] User installs both skills and sees them picked up by their agent — user: "…"

## Context

User decision 2026-11-01: two experimental skills to try in real projects and learn how they improve the agentic workflow. No `skill install` product changes yet — manual copy only until the experiments prove them. 0019's `specdev decide` is the callable interface the decide skill references.

## Review

Diff vs Plan and scope, judged 2026-11-01:

- Scope held: the two skill files plus the README section; nothing else touched. Docs-only task — the acceptance suite guards against accidental code drift.
- The decide skill's documented example was run verbatim through the 0019 command before shipping: route → `parser` 0.58, severity 1.34, both low-confidence — an honest calibration demo baked into the skill's own instructions.
- Both skills encode the experiment, not just the usage: one-line logs with RIGHT/WRONG/UNSURE (decide) and proposed/accepted (code-health) are what turn real-project use into a graduation decision.
- Known limitation, deliberate: manual install only; `specdev skill install` still ships only the core skill. Graduating a skill means teaching the installer about it — a future task, decided by the logs.
- The decide skill's example request is the contract for 0019's stdin shape — kept in sync by running it.

## Summary

Two experimental agent skills — `decide` (local decision model at judgment points, every use logged) and `code-health` (stats-driven rules derived from each project's own evidence) — with manual install and an experiment loop built in.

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

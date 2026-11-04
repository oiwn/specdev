---
id: 0021-decide-formats
status: done
scope: [src/decide.rs, src/main.rs, skills/decide/SKILL.md, skills/code-health/SKILL.md, README.md]
created: 2026-11-02
source: session 2026-11-02: prefer toon for agent context; decide ignores --format today
---
# Task: decide formats

## Plan

- [x] Wire the global `--format` into `specdev decide` via a `Report` impl: text = one compact line per question (`route: parser (0.58, conf 0.37)`; score questions show the expectation), json = pretty like every other command, toon = compact for agents
- [x] Both skills prefer `--format toon` in their instructions and examples, with the why (context is the budget)
- [x] README decide bullet gains the formats note
- [x] Feature-gated unit test on the report rendering (text/json/toon shapes); e2e hint and empty-stdin paths unchanged

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --features decide
- [x] cargo test
- [x] cargo clippy --all-features --all-targets -- -D warnings
- [x] specdev check

## Context

TOON is already the compact agent format for every other command; `decide` — the one built for agents — ignores the flag and always pretty-prints JSON. Not doing: making the `toon-format` dep optional (already in the default tree for all commands), and flipping the decide default (explicit beats pipe-detection; skills carry the preference).

## Review

Diff vs Plan and scope, judged 2026-11-02:

- Scope held: src/decide.rs (`cli` takes `Format`, `DecideReport` with text rendering), src/main.rs (passes the flag through, no-future arm unchanged), both skills, README. No new dependencies — `toon-format` was already in the default tree for every other command.
- Verified live through the release CLI on all three formats: text is one line (`next: unblock (0.86, conf 0.79)`), toon is the compact nesting, json unchanged (259 bytes pretty on the probe — toon's win grows with multi-question requests and reads better to agents).
- The unit test pins the exact text rendering (choice and score lines) and the json/toon shapes; the e2e hint and empty-stdin tests were untouched and still pass.
- The decide skill's example now shows `--format toon` inline with the context-budget rationale; code-health's stats line prefers toon for the same reason.

## Summary

`specdev decide` honors `--format text|json|toon` — one compact text line per question, or the compact TOON form for agents — and both experimental skills now prefer TOON to save context.

## Log

- 2026-11-02 created: decide formats
- 2026-11-02 set source session 2026-11-02: prefer toon for agent context; decide ignores --format today
- 2026-11-02 scope add src/decide.rs — wire Format into decide, prefer toon in both skills, docs
- 2026-11-02 scope add src/main.rs — wire Format into decide, prefer toon in both skills, docs
- 2026-11-02 scope add skills/decide/SKILL.md — wire Format into decide, prefer toon in both skills, docs
- 2026-11-02 scope add skills/code-health/SKILL.md — wire Format into decide, prefer toon in both skills, docs
- 2026-11-02 scope add README.md — wire Format into decide, prefer toon in both skills, docs
- 2026-11-02 draft approved: let's go. create 0021 and run thought it
- 2026-11-02 advance draft → ready
- 2026-11-02 scope approved: src/decide.rs, src/main.rs, skills/decide/SKILL.md, skills/code-health/SKILL.md, README.md
- 2026-11-02 advance ready → in-progress/implement
- 2026-11-02 baseline: src/skill.rs@99314199a88e, tests/cli.rs@c8f6b246ff9e
- 2026-11-02 advance in-progress/implement → in-progress/verify
- 2026-11-02 advance in-progress/verify → in-progress/review
- 2026-11-02 advance in-progress/review → approval
- 2026-11-04 approved: Also need to close as done "0020" and "0021"
- 2026-11-04 advance approval → done

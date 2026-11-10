---
id: 0027-ast-stats-application-research
status: draft
scope: [specs/tasks/0027-ast-stats-application-research.md, specs/ideas.md]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
depends: [0038-skill-specdev-feedback]
---
# Task: ast stats application research

## Plan

- [ ] Collect `specs/specdev.md` (0038) from this repo and two real projects the operator names; list each specdev feedback entry with its evidence and a proposed verdict (fix, task proposal, drop) for the operator.
- [ ] Identify actual review, refactoring, scope-overlap, and symbol-lookup workflows using 0014's stats engine and the code-health skill; define operator-reviewed questions and expected source evidence.
- [ ] Evaluate repository/real-project cases against `rg`, direct source inspection, and existing metrics; measure useful findings, false alarms, missed context, and request cost. Compare function names/signatures/docstrings, structural metrics, and revision-aware changes as separate signals.
- [ ] Bound what syn can establish: spans and syntactic references are useful; cross-crate/type-resolved calls require more than parsing. Recommend what the local service should index and cache, without inventing compiler-accurate graphs or universal complexity thresholds.
- [ ] Return useful applications, rejected signals, and an implementation proposal for the service's code index (input to 0039 and 0029) and candidate complexity hints 0016. Discuss actual workflow insights with the operator before recording them in ideas.

## Acceptance

- [ ] `specdev fmt specs/tasks/0027-ast-stats-application-research.md --check`
- [ ] `specdev check`

## Manual checks

- [ ] Operator reviews concrete examples and accepts which AST/stats applications and placement are useful.

## Context

Revised 2026-11-10 (operator): runs now, on today's CLI `specdev stats` plus `rg`, before any service is built. Its result decides what the service indexes first (0039). It also reads the `specs/specdev.md` files that agents in those projects wrote under 0038's skill rule: each entry is sorted into fix, task proposal, or drop and discussed with the operator before anything is recorded or drafted.

Trial on real projects (operator 2026-11-09, "if it's even worth"): run `specdev stats` and `rg` on this repo plus two real projects the operator names, from ordinary agent sessions, and record which questions they answer. Candidate service queries to probe: `task_context(id)` (task file plus outlines of its scoped files) and `changes_since_index` (outline of files changed since the last refresh). The verdict per tool is keep, change, or drop; dropping the whole index is a valid outcome.

Placement revised 2026-11-10: the AST engine and SurrealDB index (0029) move to the local service, reached through CLI commands rather than MCP tools; CLI `stats` stays as a service client, so 0033 (removing it) is parked in `tmp/tasks/`. The CLI stays the agent's entry point and calls a local service for heavy work; the protocol is researched in 0039. 0014 delivered the Rust AST stats engine and closed after operator acceptance; 0020 delivered the experimental code-health skill. Neither is an open applications-research task, so do not reopen their completed implementation scope. This research handles the question left in 0022 and informs 0029 and 0016.

Observed recipe flaw: `jev-hotspot` selects `.files[0].functions[0]`, which is source order rather than the worst hotspot. On `src/task/state.rs`, the first function `log` has complexity 1 while `gates` has complexity 18; metrics alone cannot justify refactoring either. The roughly 2.5 MB CLI measurement already includes syn-based stats, so AST extraction does not automatically need relocation for size.

Start read-only using current tools; test benefit before modifying thresholds or parser behavior. Scope new persistent evaluation artifacts explicitly before creating them. Findings should identify the agent action improved, baseline, returned source locations, invalidation requirements, and what remains uncertain. No automatic code-health gate or model dependency in this research.

## Evaluation handoff

- Operator accepted the 0022 handoff on 2026-11-04: broader AST/stats usefulness evaluation belongs here; 0022's baseline anchors do not establish an index benefit.
- Seed real lookup questions with `gates` in `src/task/state.rs`, `is_legal` in `src/task/transition.rs`, `task_diagnostics` in `src/check.rs`, and the git-binding rationale in `specs/overview.md`. Direct `rg` found these on 2026-11-04; these are baseline anchors, not a demonstrated index benefit. Add at least 10 independently labeled queries including misses, ambiguous names, and docstring/paraphrase questions.
- Compare direct search, qualified symbol/signature/doc extraction, and metrics-assisted inspection by correct source span, irrelevant hits, omitted context, and total agent steps/time. Sort hotspot candidates explicitly; inspect source before interpreting complexity. Do not change project thresholds based on a convenient example.
- Exercise same relative path in two worktrees, edited unsaved-on-index disk content, branch switch, deletion, malformed Rust, and repeated names in modules/impls. Distinguish parser failure from no match; report incomplete results. Record which source hash and parser configuration produced each answer.
- Deliver a recommended symbol record and minimal parser API for the service's code index, useful grade inputs for 0016, and a recommendation on what stays offline in the CLI and what the service computes. The roughly 2.5 MB reference already includes stats, so retaining offline metrics is the default unless measured evidence justifies a change.

## Summary

Evaluate practical AST/stats and symbol-index applications, their evidence limits, and CLI/service placement.

## Log

- 2026-11-04 created: ast stats application research
- 2026-11-04 scope add specs/tasks/0027-ast-stats-application-research.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add specs/ideas.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0014-rust-code-stats
- 2026-11-09 set depends 0029-mcp-code-spec-indexes
- 2026-11-09 set depends 0032-release-050, 0038-skill-specdev-feedback
- 2026-11-10 set depends 0038-skill-specdev-feedback

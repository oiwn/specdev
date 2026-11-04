---
id: 0027-ast-stats-application-research
status: draft
scope: [specs/tasks/0027-ast-stats-application-research.md, specs/ideas.md]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
depends: [0014-rust-code-stats]
---
# Task: ast stats application research

## Plan

- [ ] Identify actual review, refactoring, scope-overlap, and symbol-lookup workflows using 0014's stats engine and the code-health skill; define operator-reviewed questions and expected source evidence.
- [ ] Evaluate repository/real-project cases against `rg`, direct source inspection, and existing metrics; measure useful findings, false alarms, missed context, and request cost. Compare function names/signatures/docstrings, structural metrics, and revision-aware changes as separate signals.
- [ ] Bound what syn can establish: spans and syntactic references are useful; cross-crate/type-resolved calls require more than parsing. Recommend CLI/MCP placement and index schema without inventing compiler-accurate graphs or universal complexity thresholds.
- [ ] Return useful applications, rejected signals, and a skill/implementation proposal for 0029 and candidate complexity hints 0016. Discuss actual workflow insights with the operator before recording them in ideas.

## Acceptance

- [ ] `specdev fmt specs/tasks/0027-ast-stats-application-research.md --check`
- [ ] `specdev check`

## Manual checks

- [ ] Operator reviews concrete examples and accepts which AST/stats applications and placement are useful.

## Context

0014 delivered the Rust AST stats engine and closed after operator acceptance; 0020 delivered the experimental code-health skill. Neither is an open applications-research task, so do not reopen their completed implementation scope. This research handles the question left in 0022 and informs 0029 and 0016.

Observed recipe flaw: `jev-hotspot` selects `.files[0].functions[0]`, which is source order rather than the worst hotspot. On `src/task/state.rs`, the first function `log` has complexity 1 while `gates` has complexity 18; metrics alone cannot justify refactoring either. The roughly 2.5 MB CLI measurement already includes syn-based stats, so AST extraction does not automatically need relocation for size.

Start read-only using current tools; test benefit before modifying thresholds or parser behavior. Scope new persistent evaluation artifacts explicitly before creating them. Findings should identify the agent action improved, baseline, returned source locations, invalidation requirements, and what remains uncertain. No automatic code-health gate or model dependency in this research.

## Evaluation handoff

- Operator accepted the 0022 handoff on 2026-11-04: broader AST/stats usefulness evaluation belongs here; 0022's baseline anchors do not establish an index benefit.
- Seed real lookup questions with `gates` in `src/task/state.rs`, `is_legal` in `src/task/transition.rs`, `task_diagnostics` in `src/check.rs`, and the git-binding rationale in `specs/overview.md`. Direct `rg` found these on 2026-11-04; these are baseline anchors, not a demonstrated index benefit. Add at least 10 independently labeled queries including misses, ambiguous names, and docstring/paraphrase questions.
- Compare direct search, qualified symbol/signature/doc extraction, and metrics-assisted inspection by correct source span, irrelevant hits, omitted context, and total agent steps/time. Sort hotspot candidates explicitly; inspect source before interpreting complexity. Do not change project thresholds based on a convenient example.
- Exercise same relative path in two worktrees, edited unsaved-on-index disk content, branch switch, deletion, malformed Rust, and repeated names in modules/impls. Distinguish parser failure from no match; report incomplete results. Record which source hash and parser configuration produced each answer.
- Deliver a recommended symbol record and minimal parser API for 0029, useful grade inputs for 0016, and a CLI/MCP placement recommendation. The roughly 2.5 MB reference already includes stats, so retaining offline metrics is the default unless measured evidence justifies a change.

## Summary

Evaluate practical AST/stats and symbol-index applications, their evidence limits, and CLI/MCP placement.

## Log

- 2026-11-04 created: ast stats application research
- 2026-11-04 scope add specs/tasks/0027-ast-stats-application-research.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add specs/ideas.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0014-rust-code-stats

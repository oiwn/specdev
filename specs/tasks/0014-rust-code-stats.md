---
id: 0014-rust-code-stats
status: draft
scope: [src/stats.rs, src/main.rs, src/output.rs, specdev.toml, README.md, tests/cli.rs]
created: 2026-10-31
source: https://github.com/oiwn/specdev/issues/25
---
# Task: rust code stats

## Plan

- [ ] Add `syn` (default-features = false, features = ["parsing", "full", "visit"]); record the justification in `specs/overview.md` Dependencies — rejected: tree-sitter (C toolchain), rustc crates (unstable), hand-rolled lexer (fragile)
- [ ] `src/stats.rs`: dispatch on file extension (Rust first, other languages can slot in later); per-function cyclomatic complexity (if, while, for, if-let, while-let, match arms, `&&`/`||` in conditions, `?`), max nesting depth, fn length; per-file rollup
- [ ] `specdev stats <paths...>` subcommand wired through `output::Report` (text, json, toon)
- [ ] `[stats.rust]` thresholds in `specdev.toml`; hotspot functions flagged in output as the refactoring signal; README documents the command
- [ ] Unit tests for metric counting in `src/stats.rs`; e2e in `tests/cli.rs`, including a run over this repo's own sources

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo test
- [ ] cargo clippy --all-targets -- -D warnings
- [ ] specdev check

## Context

Issue #25. Read-only: stats parse files and run nothing; `check` gains no enforcement in this cut — the signal lives in `stats` output. Scope is exactly at `max_scope = 6`; `specs/overview.md` edits are scope-exempt (specs/ subtree).

## Log

- 2026-10-31 created: rust code stats
- 2026-10-31 set source https://github.com/oiwn/specdev/issues/25
- 2026-10-31 scope add src/stats.rs — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-10-31 scope add src/main.rs — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-10-31 scope add src/output.rs — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-10-31 scope add specdev.toml — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-10-31 scope add README.md — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-10-31 scope add tests/cli.rs — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests

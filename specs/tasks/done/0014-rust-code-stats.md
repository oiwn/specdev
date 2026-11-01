---
id: 0014-rust-code-stats
status: done
scope: [src/stats.rs, src/main.rs, README.md, tests/cli.rs, src/config.rs, Cargo.toml, Cargo.lock]
created: 2026-10-31
source: https://github.com/oiwn/specdev/issues/25
---
# Task: rust code stats

## Plan

- [x] Add `syn` as a default dependency (default-features = false, features = ["parsing", "full", "visit", "printing"] — `Spanned` for span lines rides `printing`) plus `proc-macro2` with `span-locations`; justification in `specs/overview.md` Dependencies — rejected: tree-sitter (C toolchain), rustc crates (unstable), hand-rolled lexer (fragile)
- [x] `src/stats.rs`: extension dispatch (Rust first, other languages slot in later); per fn — cyclomatic complexity (1 + `if`/`while`/`for` incl. let-forms + each match arm + `&&`/`||` + `?`; closures fold into the enclosing fn, nested fns get their own entry), max nesting depth (deepest if/loop/match chain), fn length (span lines); per-file rollup
- [x] `src/config.rs`: `[stats.rust]` with `complexity_warn = 10`, `nesting_warn = 4`, `length_warn = 60`; hotspot flags in output, `stats` always exits 0 — signal, not gate
- [x] `specdev stats <paths...>` (files or dirs, `.rs` walked) through `output::Report` — text: worst-first hotspots + per-file rollup; json/toon machine-readable; README documents command and config
- [x] Unit tests pinning every metric definition on small fixtures; e2e in `tests/cli.rs` on a fixture with known numbers plus a run over this repo's own sources

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo test
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check

## Manual checks

- [x] `specdev stats src/` output on this repo reads sane to the user — user: "looks good to me, we'll test it on a real project"

## Context

Issue #25. Read-only: stats parse files and run nothing; `check` gains no enforcement in this cut — the signal lives in `stats` output. Decisions 2026-11-01: syn is a default dep, not feature-gated (~3 small pure-Rust crates; the decide feature stays the only opt-in); metric definitions and threshold defaults agreed as written above; exit 0 always. Scope is 7 entries — one over `max_scope`, accepted deliberately: `src/config.rs` was missing from the draft.

## Review

Diff vs Plan and scope, judged 2026-11-01:

- Scope held at 7 entries (one over `max_scope`, deliberate — `src/config.rs` was missing from the draft; `src/output.rs` and `specdev.toml` were dropped after it became clear the `Report` trait sufficed and the repo's config keeps defaults). Cargo.toml/Cargo.lock declared for the syn/proc-macro2 additions.
- Metric definitions are pinned by 13 unit tests (cc, arms, `&&`/`||`, `?`, closures folding, nested-fn isolation, loop-nesting-without-branch, span length, methods) plus two e2e tests: a temp fixture with hand-computed numbers (cc 6 / nest 2 / len 11) asserting text and JSON, and a self-run over `src/` asserting parse errors and non-`.rs` files stay findings, never failures.
- Signal quality on the dogfood run: 39 hotspots across 438 fns; top offenders `transition::replay` (cc 36, 187 lines) and `task/state.rs::set` — exactly the issue #25 refactoring signal.
- One trap found and handled: an older *installed* specdev rejects `specdev.toml` files containing `[stats.rust]` (`deny_unknown_fields`), so the repo's own config omits the block (defaults are identical); `init` writes it for new projects. Reinstalling (`cargo install --path .`) after this lands removes the constraint.
- `syn`'s `printing` feature is on (plan said parsing/full/visit) because the `Spanned` trait needed for span lines rides it; +`quote`, still pure-Rust. Recorded in overview Dependencies.

## Summary

`specdev stats <paths...>`: per-fn cyclomatic complexity, nesting, and length from the Rust AST via syn, hotspot flags against `[stats.rust]` thresholds — a refactoring signal that always exits 0, with json/toon output for agents.

## Log

- 2026-10-31 created: rust code stats
- 2026-10-31 set source https://github.com/oiwn/specdev/issues/25
- 2026-10-31 scope add src/stats.rs — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-10-31 scope add src/main.rs — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-10-31 scope add src/output.rs — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-10-31 scope add specdev.toml — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-10-31 scope add README.md — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-10-31 scope add tests/cli.rs — new stats module, subcommand + Report wiring, thresholds, docs, e2e tests
- 2026-11-01 scope add src/config.rs — the [stats.rust] thresholds parse through the config module
- 2026-11-01 draft approved: go
- 2026-11-01 advance draft → ready
- 2026-11-01 scope approved: src/stats.rs, src/main.rs, src/output.rs, specdev.toml, README.md, tests/cli.rs, src/config.rs
- 2026-11-01 advance ready → in-progress/implement
- 2026-11-01 baseline: .gitignore@80c1bd8b2d69, AGENTS.md@89b028c0f9fa, Cargo.lock@de5116cac706, Cargo.toml@069e87e385fe, src/decide.rs@dfd1d85c689f, tests/fixtures/decide/golden.json@356c086a080f, tests/fixtures/decide/reference/gen_golden.py@0e4839866662, tests/fixtures/decide/reference/pyproject.toml@89ecd627734f, tests/fixtures/decide/reference/uv.lock@f008272a163f
- 2026-11-01 scope add Cargo.toml — syn + proc-macro2(span-locations) default dependencies for the stats command
- 2026-11-01 scope add Cargo.lock — syn + proc-macro2(span-locations) default dependencies for the stats command
- 2026-11-01 scope rm src/output.rs — the Report trait sufficed; output.rs never changed
- 2026-11-01 scope rm specdev.toml — block added then reverted — the repo keeps defaults so older installed binaries still parse it
- 2026-11-01 advance in-progress/implement → in-progress/verify
- 2026-11-01 advance in-progress/verify → in-progress/review
- 2026-11-01 advance in-progress/review → approval
- 2026-11-01 approved: looks good to me, we'll test it on a real project
- 2026-11-01 advance approval → done

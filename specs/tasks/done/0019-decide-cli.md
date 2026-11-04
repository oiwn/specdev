---
id: 0019-decide-cli
status: done
scope: [src/main.rs, src/decide.rs, README.md, tests/cli.rs, examples/parity/main.rs, Cargo.toml]
created: 2026-11-01
source: session 2026-11-01: portable interface for the decide skill (0020)
---
# Task: decide cli

## Plan

- [x] `specdev decide [--device cpu|metal]` behind the `decide` feature: a System One-shaped request (`{"state", "questions"}`) on stdin, answers with probabilities (plus top, choice confidence, score expectation) as JSON on stdout; exit 0 on answered decisions, 1 only on load/parse errors
- [x] Built without the feature the command still exists and prints a one-line hint to rebuild with `--features decide` — no cfg-gated clap surprise
- [x] README: one bullet under CLI commands
- [x] e2e covers the hint path (default build); a feature-gated unit test covers request validation and answer shaping

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --features decide
- [x] cargo test
- [x] cargo test --all-features (prek's entry; now model-free, ~2 s)
- [x] cargo run --release --features decide --example parity -- --bin ./target/release/specdev
- [x] cargo clippy --all-features --all-targets -- -D warnings
- [x] specdev check

## Context

Portable interface for the experimental `decide` skill (0020): agents on any project call `specdev decide`, not the Python reference. Exit semantics mirror `stats`: answered decisions are never failures. Probabilities and confidence are always in the output — the skill's "never decide silently" rule starts here.

The CLI interface was delivered and verified. The subsequent decision to move inference into a separate MCP binary is tracked in 0023/0024 and `specs/binaries.md`; that migration is future work, not unfinished scope in this task.

## Review

Diff vs Plan and scope, judged 2026-11-01, two fix rounds:

- Round 1 (user-caught): the hint-path e2e test was build-config-fragile — with the feature on, the real handler ran instead. Now two cfg-gated variants: without the feature → rebuild hint; with it → empty stdin is a clean usage error before any model load.
- Round 2 (user-caught, commit hook stalled): prek runs `cargo test --all-features`, and golden parity in debug took ~5 min. Per the user's call, parity left the test suite entirely: `examples/parity` drives the real `specdev decide` CLI per golden case (env-resolved binary or `--bin <path>`, installed binary by default), 15/15 at worst |dp| 0.0012 in ~9 s release. Both `cargo test` configurations are now model-free and ~2 s.
- Scope held: src/main.rs, src/decide.rs (cli + answer shaping; parity test removed, pointer comment kept), README, tests/cli.rs, examples/parity/main.rs, Cargo.toml (`[[example]] parity`, required-features decide).
- The example tests the public surface end to end — stdin JSON, answer shaping included — which the old in-module test never did.
- Lessons recorded in overview gotchas: tests that assert feature-dependent behavior must be cfg-gated, and model-loading checks never belong in `cargo test` because hooks enable features.

## Summary

`specdev decide [--device cpu|metal]`: stdin JSON request in, answers with probabilities, top, and confidence out — the portable, feature-gated interface the decide skill (0020) calls.

## Log

- 2026-11-01 created: decide cli
- 2026-11-01 set source session 2026-11-01: portable interface for the decide skill (0020)
- 2026-11-01 scope add src/main.rs — decide subcommand, answer shaping, docs, hint-path e2e
- 2026-11-01 scope add src/decide.rs — decide subcommand, answer shaping, docs, hint-path e2e
- 2026-11-01 scope add README.md — decide subcommand, answer shaping, docs, hint-path e2e
- 2026-11-01 scope add tests/cli.rs — decide subcommand, answer shaping, docs, hint-path e2e
- 2026-11-01 draft approved: go on
- 2026-11-01 advance draft → ready
- 2026-11-01 scope approved: src/main.rs, src/decide.rs, README.md, tests/cli.rs
- 2026-11-01 advance ready → in-progress/implement
- 2026-11-01 advance in-progress/implement → in-progress/verify
- 2026-11-01 advance in-progress/verify → in-progress/review
- 2026-11-01 advance in-progress/review → approval
- 2026-11-01 advance approval → in-progress/fix (revision)
- 2026-11-01 baseline: skills/code-health/SKILL.md@b8c38f455f17, skills/decide/SKILL.md@0352adb90e8c
- 2026-11-01 advance in-progress/fix → in-progress/verify
- 2026-11-01 advance in-progress/verify → in-progress/review
- 2026-11-01 advance in-progress/review → approval
- 2026-11-01 advance approval → in-progress/fix (revision)
- 2026-11-01 baseline: skills/code-health/SKILL.md@b8c38f455f17, skills/decide/SKILL.md@0352adb90e8c
- 2026-11-01 scope add examples/parity/main.rs — parity moves out of cargo test into an explicit example driving the decide CLI
- 2026-11-01 scope add Cargo.toml — parity moves out of cargo test into an explicit example driving the decide CLI
- 2026-11-01 advance in-progress/fix → in-progress/verify
- 2026-11-01 advance in-progress/verify → in-progress/review
- 2026-11-01 advance in-progress/review → approval
- 2026-11-04 approved: btw i think it's time to close specs/tasks/0019-decide-cli.md we did it, tests but picking different direction
- 2026-11-04 advance approval → done

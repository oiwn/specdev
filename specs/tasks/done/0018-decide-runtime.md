---
id: 0018-decide-runtime
status: done
scope: [src/decide.rs, src/main.rs, Cargo.toml, tests/**, AGENTS.md]
created: 2026-10-31
source: session 2026-10-31: make decide production, move machinery into the codebase
depends: [0013-local-decision-model-spike]
---
# Task: decide runtime

## Plan

- [x] `src/decide.rs` behind the `decide` feature: loader (HF cache via hf-hub, `model.` key prefix), pointer-head `predict` with probabilities; errors map into the crate `Error` (feature-gated variant)
- [x] Golden replay test inline in the module, `#[cfg(all(test, feature = "decide"))]`, against `tests/fixtures/decide/golden.json`; default `cargo test` (no feature) untouched
- [x] Relocate `examples/decide/golden/golden.json` to `tests/fixtures/decide/` and the uv reference env (`pyproject.toml`, `uv.lock`, `gen_golden.py`) to `tests/fixtures/decide/reference/` (regeneration path updated in the script)
- [x] Remove `examples/decide/` entirely and the `[[example]]` manifest entry — the module + tests supersede the spike example, so nothing is left to delete by hand
- [x] Amend the AGENTS.md principle line to match factory.md (local decision model, probabilities only, opt-in feature)
- [x] Spec updates: overview architecture entry for `src/decide.rs`, gotcha paths

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --features decide
- [x] cargo test --release --features decide
- [x] cargo test
- [x] cargo clippy --all-features --all-targets -- -D warnings
- [x] specdev check

## Manual checks

- [x] User confirms the uv reference env still regenerates goldens from its new home — user: "0018 looks good 50ms/case"

## Context

User decision 2026-10-31: "make it production, fast enough to be used from the cli." Promotes the 0013/0017 spike machinery from `examples/decide/` into the crate; CLI chokepoints (ranking, complexity hint) remain 0015/0016, which build on this module. The feature stays off by default — production wiring, not default behavior.

## Review

Diff vs Plan and scope, judged 2026-10-31:

- Faithful promotion, not a rewrite: `src/decide.rs` is the 0013 port behind a small API (`Decide::load`, `Decide::predict` returning per-option probabilities), errors mapped into the crate `Error` via a feature-gated variant. No new dependencies; the default build and CI are untouched (plain `cargo test` passes without the feature, `cargo test --release --features decide` runs the golden parity in ~7.5 s).
- Goldens relocated to `tests/fixtures/decide/golden.json`; the uv reference env (pyproject + lock + `gen_golden.py`) to `tests/fixtures/decide/reference/` with the output path updated. The old venv died with `examples/decide/`; a `uv sync` in the new home restores it (Manual check).
- The spike example is fully removed (dir + `[[example]]` entry) — the user's "I'll delete decide" is covered; nothing dangles.
- Known wart, deliberate: `#[allow(dead_code)]` on `mod decide` with a pointer to 0015/0016 — the module has no CLI callers yet by design. Recorded in overview gotchas so it is removed when the chokepoints land.
- AGENTS.md principle line now matches factory.md; overview architecture and gotchas updated to the new paths. Scope held; `examples/decide/**` was dropped from scope after the deletion so the entry would not dangle (untracked dir, no git trace).

## Summary

Decide runtime promoted into the crate: `src/decide.rs` behind the opt-in `decide` feature with a golden-parity test (~7.5 s, release), fixtures and the uv regeneration env under `tests/fixtures/decide/`, spike example removed.

## Log

- 2026-10-31 created: decide runtime
- 2026-10-31 set source session 2026-10-31: make decide production, move machinery into the codebase
- 2026-10-31 set depends 0013-local-decision-model-spike
- 2026-10-31 scope add src/decide.rs — runtime module + wiring, manifest example removal, golden fixtures and uv reference relocate, principle line
- 2026-10-31 scope add src/main.rs — runtime module + wiring, manifest example removal, golden fixtures and uv reference relocate, principle line
- 2026-10-31 scope add Cargo.toml — runtime module + wiring, manifest example removal, golden fixtures and uv reference relocate, principle line
- 2026-10-31 scope add tests/** — runtime module + wiring, manifest example removal, golden fixtures and uv reference relocate, principle line
- 2026-10-31 scope add examples/decide/** — runtime module + wiring, manifest example removal, golden fixtures and uv reference relocate, principle line
- 2026-10-31 scope add AGENTS.md — runtime module + wiring, manifest example removal, golden fixtures and uv reference relocate, principle line
- 2026-10-31 draft approved: let's make it production, looks fast enough to be used from the cli
- 2026-10-31 advance draft → ready
- 2026-10-31 scope approved: src/decide.rs, src/main.rs, Cargo.toml, tests/**, examples/decide/**, AGENTS.md
- 2026-10-31 advance ready → in-progress/implement
- 2026-10-31 baseline: .gitignore@80c1bd8b2d69, Cargo.lock@de5116cac706
- 2026-10-31 scope rm examples/decide/** — dir deleted as planned; untracked, so no git trace remains — entry would dangle
- 2026-10-31 advance in-progress/implement → in-progress/verify
- 2026-10-31 advance in-progress/verify → in-progress/review
- 2026-10-31 advance in-progress/review → approval
- 2026-11-01 approved: go, 0018 looks good 50ms/case
- 2026-11-01 advance approval → done

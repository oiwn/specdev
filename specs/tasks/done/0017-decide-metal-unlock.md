---
id: 0017-decide-metal-unlock
status: done
scope: [examples/decide/**, Cargo.toml, specs/overview.md, Cargo.lock]
created: 2026-10-31
source: session 2026-10-31: try candle+Metal unlock in-crate before a separate GPU project
depends: [0013-local-decision-model-spike]
---
# Task: decide metal unlock

## Plan

- [x] Diagnose candle 0.11 Metal coverage — nothing missing: candle-nn ships Metal paths for its fused ops (rmsnorm_f16 etc. in candle-metal-kernels) behind **its own `metal` feature**, which `decide-metal` didn't enable
- [x] Fix: add `candle-nn/metal` to `decide-metal` (one line in Cargo.toml); no model copy, no composed ops, no custom shaders needed
- [x] Parity vs the goldens on Metal (f16): 15/15, 0 argmax mismatches, worst |dp| 0.0025; ~69 ms/case warm vs CPU f32 538 ms (7.8x — MLX-class)
- [x] Update 0013's Metal statements (Findings, Manual check) and the overview notes to the outcome
- [x] Verdict: in-crate GPU sufficient — no separate wgpu/MLX project is warranted by any perf gap

## Findings

- **Root cause:** `decide-metal` enabled only `candle-core/metal`. candle-nn's custom ops (rms-norm, fused silu, softmax variants) compile their `metal_fwd` behind candle-nn's `metal` feature; without it the default custom-op hook errors with `no metal implementation for rms-norm`. The kernels were never missing — the flag was.
- **Metal parity (f16, release, warm):** 15/15 questions, 0 argmax mismatches, worst |dp| 0.0025 — tighter than the CPU f32 run (0.0012 vs MLX fp16 is same-precision agreement).
- **Latency:** ~69 ms/case on Metal vs ~538 ms/case CPU f32 (7.8x), matching the MLX Python reference (60–120 ms). Good chokepoint speed: a 5-question ranking call sits around 0.3–0.5 s end-to-end including model load overhead.
- **Verdict:** the separate GPU/NPU project is unnecessary for specdev's needs. If it is ever wanted for its own sake (wgpu portability, learning), the baseline to beat is 69 ms/case; NPU stays dropped (no ecosystem path, no payoff at 0.6B).

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --features decide --examples
- [x] cargo run --release --features decide-metal --example decide -- --device metal
- [x] cargo test
- [x] cargo clippy --all-features --all-targets -- -D warnings
- [x] specdev check

## Manual checks

- [x] Metal latency and parity numbers look good on the user's Mac — user: "Ok i see all looks good"

## Context

Follow-up to 0013 (at approval): `--device metal` errors at load — candle 0.11 lacks an rms-norm Metal kernel. Goal: in-crate GPU inference in `examples/decide`; the separate project question is decided by measured perf, not preference. Decision 2026-10-31: try the cheap unlock first.

## Review

Diff vs Plan and scope, judged 2026-10-31:

- The plan's heavyweight steps (model copy, composed ops, custom Metal shader) were never needed — the diagnosis found a feature-flag gap, and the entire change is one line in `decide-metal` plus Cargo.lock entries. Scope: Cargo.toml, Cargo.lock (declared after the fact with a reason), overview corrections; examples/decide needed no change at all.
- Evidence: Metal parity 15/15, 0 argmax mismatches, worst |dp| 0.0025, ~69 ms/case warm — the acceptance command itself gates on parity (non-zero exit on mismatch), so the ticked box is the passing run.
- 0013's superseded statements corrected in place (Findings parity bullet, Manual check now lists both Metal and CPU numbers); overview dependency line and gotcha updated — the candle-nn/metal trap is exactly the kind of durable knowledge the gotchas section is for.
- Verdict recorded: no separate GPU project; NPU stays dropped. Nothing deferred.

## Summary

Metal GPU inference unlocked in-crate by one feature flag (`candle-nn/metal`): parity 15/15 at |dp| 0.0025, ~69 ms/case — MLX-class, no separate project needed.

## Log

- 2026-10-31 created: decide metal unlock
- 2026-10-31 set source session 2026-10-31: try candle+Metal unlock in-crate before a separate GPU project
- 2026-10-31 set depends 0013-local-decision-model-spike
- 2026-10-31 scope add examples/decide/** — model copy + metal path in the example, cargo comment, gotcha update
- 2026-10-31 scope add Cargo.toml — model copy + metal path in the example, cargo comment, gotcha update
- 2026-10-31 scope add specs/overview.md — model copy + metal path in the example, cargo comment, gotcha update
- 2026-10-31 draft approved: let's go
- 2026-10-31 advance draft → ready
- 2026-10-31 scope approved: examples/decide/**, Cargo.toml, specs/overview.md
- 2026-10-31 advance ready → in-progress/implement
- 2026-10-31 baseline: .gitignore@80c1bd8b2d69, Cargo.lock@bc737d97b0e3
- 2026-10-31 scope add Cargo.lock — candle-nn/metal pulls metal-kernel crates into the lockfile
- 2026-10-31 advance in-progress/implement → in-progress/verify
- 2026-10-31 advance in-progress/verify → in-progress/review
- 2026-10-31 advance in-progress/review → approval
- 2026-10-31 approved: Ok i see all looks good. let's make it production, looks fast enough to be used from the cli
- 2026-10-31 advance approval → done

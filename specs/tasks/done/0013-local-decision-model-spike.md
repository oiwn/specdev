---
id: 0013-local-decision-model-spike
status: done
scope: [specs/factory.md, specs/overview.md, Cargo.toml, Cargo.lock, .gitignore, examples/decide/**]
created: 2026-10-31
source: https://github.com/oiwn/specdev/issues/24
---
# Task: local decision model spike

## Plan

- [x] Survey open Jev-like decision models and Rust runtimes; verdicts into Findings
- [x] uv reference env in `examples/decide/reference/` with `tinyjev[mlx]` (pyproject + uv.lock committed; venv and HF model cache stay outside the repo) — user preference, set up and smoke-tested by the user 2026-10-31; goldens generated into `examples/decide/golden/`
- [x] `decide` cargo feature: optional candle/tokenizers/hf-hub deps, `examples/decide/main.rs` behind `required-features` — default build stays lean, spike lives in-crate
- [x] Load TinyJev-0.6B: merged fp16 `model.safetensors`, fp32 `head.safetensors`, fitted temperature from `tinyjev.json`; cache after first download
- [x] Port pointer-head scoring: `<state>/<q>/<opt>/<decide>` rows, one forward pass, hidden-state dot products at `</opt>` x `<decide>`, softmax, temperature; phrase `noul` as `choice` (0.6B yes-bias)
- [x] `gen_golden.py` in the reference env: ~20 specdev-shaped questions, warmup then measure, checkpoint revision recorded; then parity — Rust matches the goldens within tolerance, CPU vs Metal latency recorded on the user's 16 GB Mac
- [x] Amend the "never calls an LLM" principle in `specs/factory.md` and `specs/overview.md`: local in-process decision model behind the `decide` feature, opt-in, never text generation
- [x] Firm up 0015/0016: `src/decide.rs` in-process runtime behind the same feature; no HTTP fallback code (System One HTTP stays a Findings note)

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --features decide --examples
- [x] cargo test
- [x] cargo clippy --all-features --all-targets -- -D warnings
- [x] specdev check

## Manual checks

- [x] Inference latency is acceptable to the user — Metal ~69 ms/case, CPU ~538 ms/case (release, 0017) — user: "Ok i see all looks good"

## Context

Issue #24. Decisions 2026-10-31: Rust-native in-process inference — no local server, no Python at runtime, no hosted API. macOS Apple Silicon 16 GB, English only. candle + TinyJev-0.6B is the only spike path; the spike lives in-crate as a featured example. specdev keeps determinism: the `decide` feature is opt-in and off by default, probabilities always shown, nothing decides silently. This task ships the spike plus spec edits; product wiring is 0015/0016.

## Findings

Survey 2026-10-31, for an English-only, 16 GB Apple-Silicon target:

- **Rust path verdicts:**
  - **Chosen — candle + TinyJev-0.6B** (MIT; Qwen3-0.6B-Base + Kev pointer head, merged fp16 weights + fp32 head + fitted temperature + `tokenizer.json`): dense Qwen3, no hybrid DeltaNet layers (those make the 4B models hard). The delimiter tokens are Qwen's own (`<|fim_prefix|>` etc.), so no added-token work.
  - **Rejected — llama-cpp-2/GGUF**: the pointer head needs per-position hidden states llama.cpp does not expose; C++ build; Qwen3.5-hybrid support uncertain.
  - **Rejected — tract/ONNX + Laya**: mechanically viable; Laya near chance zero-shot (fine-tune base, not an engine).
  - **Noted:** Kev (best fine-tuning story, Python server), Tev1 (Ollama-shipped 4B), TinyDecide (10M) — all System One shaped, none with a Rust runtime; mlx-rs too young. Jev: hosted, closed — excluded.
- **Integration consequence:** candle deps behind the `decide` feature keep the default tree lean; the model is cached after first HF download (shared with the Python env); `[decide]` config stays off by default; 0015/0016 wire `src/decide.rs` in-process. System One HTTP stays a documented future option, no code.
- **Smoke test 2026-10-31** (uv env, MLX, user's Mac): correct judgment on a blocked task (`unblock` 0.80). Fitted temperature **1.4641** — the 1.0 in raw output is the request default; the head divides by 1.4641 internally.
- **Parity 2026-10-31 (cpu, f32, release):** 15/15 questions match the MLX goldens, 0 argmax mismatches, worst |dp| **0.0012**; ~538 ms/case warm. Metal first failed ("no metal implementation for rms-norm"), superseded same day by 0017 — the missing piece was `candle-nn/metal`, not a kernel; Metal (f16) passes at 0.0025, ~69 ms/case. Tokenizer fidelity and row-format parity held (Qwen's own delimiter tokens).
- **Zero-shot quality on specdev questions:** ~7/10 sensible — good on coarse signals (stale ctx, split-a-big-draft, blocked triage, review verdict), wrong on pipeline-rule nuances (verify-failure, depends-in-approval, dependency-vs-dependent priority). So 0015/0016 output is advisory with probabilities shown, never silent; fine-tuning on specdev labels (Kev recipe) is the future lever.

## Review

Diff vs Plan and scope, judged 2026-10-31:

- Scope held: Cargo.toml/Cargo.lock (decide + decide-metal features, four optional deps), .gitignore (python artifacts), examples/decide/** (main.rs spike, reference/ uv env by the user, golden/ fixtures), factory.md + overview.md principle and dependency notes. Nothing outside; 0015/0016 firmed in place (specs-exempt).
- Port deviations are documented in Findings and overview gotchas (plain rows vs shared-prefix, f32 vs fp16, model rebuild per case); measured parity |dp| 0.0012 says none of them matters.
- Metal unavailable in candle 0.11 (no rms-norm kernel); recorded, feature kept, Manual check reworded to CPU latency.
- Golden generation is reproducible: pinned uv lock, warmup first, snapshot revision inside golden.json; tolerance 0.05 plus argmax match.
- Deferred, recorded for the user: AGENTS.md still says "never calls an LLM" verbatim (root file, out of scope); `[decide]` config wiring belongs to 0015.

## Summary

Rust-native TinyJev-0.6B decisions proven in-crate: the candle port matches the MLX reference at worst |dp| 0.0012 (~0.5 s/case CPU release), behind an opt-in `decide` feature that leaves the default tree untouched.

## Log

- 2026-10-31 created: local decision model spike
- 2026-10-31 set source https://github.com/oiwn/specdev/issues/24
- 2026-10-31 scope add specs/factory.md — spike output is spec edits plus firmer follow-up plans
- 2026-10-31 scope add specs/overview.md — spike output is spec edits plus firmer follow-up plans
- 2026-10-31 scope add specs/tasks/0015-task-priority-ranking.md — spike output is spec edits plus firmer follow-up plans
- 2026-10-31 scope add specs/tasks/0016-task-complexity-hint.md — spike output is spec edits plus firmer follow-up plans
- 2026-10-31 scope rm specs/tasks/0015-task-priority-ranking.md — specs/ subtree is scope-exempt; the plan text covers the firming edits
- 2026-10-31 scope rm specs/tasks/0016-task-complexity-hint.md — specs/ subtree is scope-exempt; the plan text covers the firming edits
- 2026-10-31 scope add Cargo.toml — decide feature with optional candle deps, lockfile entries, in-crate spike example
- 2026-10-31 scope add Cargo.lock — decide feature with optional candle deps, lockfile entries, in-crate spike example
- 2026-10-31 scope add examples/decide/main.rs — decide feature with optional candle deps, lockfile entries, in-crate spike example
- 2026-10-31 scope rm examples/decide/main.rs — one glob covers the Rust spike, the uv reference env, and the golden fixtures
- 2026-10-31 scope add examples/decide/reference — spike home: main.rs, reference/ env, golden/ fixtures; gitignore gains python artifacts
- 2026-10-31 scope add .gitignore — spike home: main.rs, reference/ env, golden/ fixtures; gitignore gains python artifacts
- 2026-10-31 scope rm examples/decide/reference — shell glob expansion mangled the entry; re-adding quoted
- 2026-10-31 scope add examples/decide/** — spike home: main.rs, reference/ env, golden/ fixtures
- 2026-10-31 draft approved: ok let's do implement the rest
- 2026-10-31 advance draft → ready
- 2026-10-31 scope approved: specs/factory.md, specs/overview.md, Cargo.toml, Cargo.lock, .gitignore, examples/decide/**
- 2026-10-31 advance ready → in-progress/implement
- 2026-10-31 advance in-progress/implement → in-progress/verify
- 2026-10-31 advance in-progress/verify → in-progress/review
- 2026-10-31 advance in-progress/review → approval
- 2026-10-31 approved: Ok i see all looks good. let's make it production, looks fast enough to be used from the cli
- 2026-10-31 advance approval → done

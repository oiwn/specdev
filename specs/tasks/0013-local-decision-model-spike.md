---
id: 0013-local-decision-model-spike
status: draft
scope: [specs/factory.md, specs/overview.md, Cargo.toml, Cargo.lock, examples/decide/main.rs]
created: 2026-10-31
source: https://github.com/oiwn/specdev/issues/24
---
# Task: local decision model spike

## Plan

- [x] Survey open Jev-like decision models and Rust runtimes; verdicts into Findings
- [ ] `decide` cargo feature: optional candle/tokenizers/hf-hub deps, `examples/decide/main.rs` behind `required-features` — default build stays lean, spike lives in-crate
- [ ] Load TinyJev-0.6B: merged fp16 `model.safetensors`, fp32 `head.safetensors`, fitted temperature from `tinyjev.json`; cache after first download
- [ ] Port pointer-head scoring: `<state>/<q>/<opt>/<decide>` rows, one forward pass, hidden-state dot products at `</opt>` x `<decide>`, softmax, temperature; phrase `noul` as `choice` (0.6B yes-bias)
- [ ] Parity vs the Python reference on ~20 specdev-shaped questions (golden outputs generated once); record CPU vs Metal latency on the user's 16 GB Mac
^^^ i prefer to use uv let's setup it first along with TinyJev
- [ ] Amend the "never calls an LLM" principle in `specs/factory.md` and `specs/overview.md`: local in-process decision model behind the `decide` feature, opt-in, never text generation
- [ ] Firm up 0015/0016: `src/decide.rs` in-process runtime behind the same feature; no HTTP fallback code (System One HTTP stays a Findings note)

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --features decide --examples
- [ ] cargo test
- [ ] cargo clippy --all-features --all-targets -- -D warnings
- [ ] specdev check

## Manual checks

- [ ] Spike runs on the user's Mac (Metal path) and latency is acceptable — user: "…"

## Context

Issue #24. Decisions 2026-10-31: Rust-native in-process inference — no local server, no Python at runtime, no hosted API. macOS Apple Silicon 16 GB, English only. candle + TinyJev-0.6B is the only spike path; the spike lives in-crate as a featured example. specdev keeps determinism: the `decide` feature is opt-in and off by default, probabilities always shown, nothing decides silently. This task ships the spike plus spec edits; product wiring is 0015/0016.

## Findings

Survey 2026-10-31, for an English-only, 16 GB Apple-Silicon target:

- **Model landscape** — everything except Jev speaks TypeSafe's System One shape (state + typed questions in, calibrated probabilities out):
  - **Kev** (Apache-2.0) — 0.8B/4B/9B/27B on Qwen3.5/3.8 bases plus a LoRA pointer head; Mac serving via MLX (0.8B on any Apple Silicon, 4B needs 32 GB); Python server; strongest fine-tuning story.
  - **TinyJev** (MIT) — 0.6B is Qwen3-0.6B-Base plus the Kev pointer head (1.2 GB, ~85 ms/case on a base M1 via MLX); 4B v2 runs inside Ollama 0.35.1+ (~2 s/case). OD-500: 88% (0.6B), 98% (4B v2).
  - **Tev1** (Together AI, MIT) — 4B decision model shipped through Ollama.
  - **Laya** (Apache-2.0) — non-autoregressive ModernBERT, 33 ms/pass, but base checkpoints are near chance zero-shot (0.362 on typed-decisions); a fine-tune base, not a zero-shot engine.
  - **TinyDecide** — 10M params, ~6 MB; same fine-tune-base story.
  - **Jev** — hosted, closed weights; excluded by decision.
- **Rust path verdicts:**
  - **Chosen — candle** (HF, pure Rust, safetensors-native, Metal): TinyJev-0.6B's backbone is dense Qwen3-0.6B, no hybrid DeltaNet layers (those make the 4B models hard). The checkpoint ships merged fp16 weights plus a separate fp32 pointer head, a fitted temperature, and HF `tokenizer.json` — no LoRA merge needed.
  - **Rejected — llama-cpp-2/GGUF**: the pointer head needs per-position hidden states llama.cpp does not expose; C++ build; Qwen3.5-hybrid support uncertain.
  - **Rejected — tract/ONNX + Laya**: mechanically viable; Laya too weak zero-shot.
  - **Noted — mlx-rs**: bindings young; what the Python runtimes use on Mac; revisit if it matures.
- **Spike risks:** tokenizer fidelity for the added tokens (`<state>`, `<q>`, `<opt>`, `<decide>`); exact row format and escaping parity with `kev/model.py`; fp16 on CPU means casting to f32 (~2.4 GB resident); 0.6B answers yes to statement-form `noul` — phrase as `choice`.
- **Integration consequence:** candle deps behind the `decide` feature keep the default tree lean; the model is cached after first HF download; `[decide]` config stays off by default; 0015/0016 wire `src/decide.rs` in-process. System One HTTP stays a documented future option, no code.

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

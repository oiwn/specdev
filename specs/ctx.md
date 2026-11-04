# Current Task Context: 0.4.0 — trust + papercuts

State: in progress

## Plan

- [x] Tasks 0001–0010: the 0.4.0 batch + skill-stale — all closed and committed by the user
- [ ] Task 0011: nix flake — drafted, awaiting user approve
- [ ] Task 0012: homebrew tap (build matrix + release tarballs + formula) — drafted, awaiting user approve
- [x] Tasks 0013–0018: decision-model spike → metal unlock → decide runtime + 0014 rust code stats, all closed and CHANGELOG'd
- [x] Task 0020: experimental skills (decide, code-health) — accepted; global installation and agent pickup verified
- [x] Task 0021: decide formats — accepted
- [x] Task 0022: MCP/memory research — accepted and closed; follow-up drafts ready for review
- [ ] Parallel-tasks design (#21.5 + entity registry) — next, in ctx, after the distribution tasks

## Context

Release commits ac0b179 and 5efb3a2 are in; the user runs the release PR/merge himself. Agreed 2026-10-27: distribution first (nix, homebrew — consuming the "Release binaries" idea), then the A+B design (non-overlap, dep graph, entities; entity shape decided during design). Agreed 2026-10-31 (issues #24/#25): decision-model work is Rust-native in-process inference only (candle + TinyJev-0.6B behind a `decide` feature) — no server, no Python at runtime, never hosted; 0013 spikes it before 0015/0016 firm up. The 0.4.0 ctx task has every box ticked — archiving it to CHANGELOG and resetting this file waits for the user's word.

## Next

No task is in progress. Start the next session by reviewing draft 0023 (slim CLI binary) against `specs/binaries.md`. User settled full MCP ownership of inference and supporting machinery; remove CLI decide/features without a thin client. Broader evaluation is handed to 0026/0027/0029. Generic protocol clients verify shared access; app-specific testing is optional. This supersedes the earlier CLI-only/no-server direction above.

Recommended implementation next: review draft 0023 against `specs/binaries.md`, finalize crate paths and asset/parity migration scope, then obtain draft approval. Sequence: 0023 CLI/core split → 0024 MCP bootstrap → 0025 independent delivery workflow. Reconcile distribution drafts 0011/0012 with that layout before implementing packaging; the tap still needs the user's `oiwn/homebrew-tap` repo. Research drafts 0026/0027 can use existing tools once approved; 0015/0016 await their evidence and revised MCP-based plans. No product implementation is approved.

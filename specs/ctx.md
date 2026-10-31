# Current Task Context: 0.4.0 — trust + papercuts

State: in progress

## Plan

- [x] Tasks 0001–0010: the 0.4.0 batch + skill-stale — all closed and committed by the user
- [ ] Task 0011: nix flake — drafted, awaiting user approve
- [ ] Task 0012: homebrew tap (build matrix + release tarballs + formula) — drafted, awaiting user approve
- [ ] Tasks 0013–0016 (issues #24, #25): decision-model spike → priority ranking → complexity hint, plus rust code stats — drafted, awaiting user review and approve
- [ ] Parallel-tasks design (#21.5 + entity registry) — next, in ctx, after the distribution tasks

## Context

Release commits ac0b179 and 5efb3a2 are in; the user runs the release PR/merge himself. Agreed 2026-10-27: distribution first (nix, homebrew — consuming the "Release binaries" idea), then the A+B design (non-overlap, dep graph, entities; entity shape decided during design). Agreed 2026-10-31 (issues #24/#25): decision-model work is Rust-native in-process inference only (candle + TinyJev-0.6B behind a `decide` feature) — no server, no Python at runtime, never hosted; 0013 spikes it before 0015/0016 firm up. The 0.4.0 ctx task has every box ticked — archiving it to CHANGELOG and resetting this file waits for the user's word.

## Next

User approves 0011 and 0012 (`task approve 11|12 --note "…"`), then implement both; the tap task needs the user to create the `oiwn/homebrew-tap` repo before its Manual checks can close. Tasks 0013–0016 are drafted for `^^^` review and approve.

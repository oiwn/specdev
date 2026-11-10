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

No task in progress. Reapproach agreed 2026-11-10: the CLI calls a local service instead of agents calling MCP; Protocol agreed 2026-11-10: HTTP + JSON over a user-only Unix socket, axum server `specdev-server`, CLI `service` feature (default on) as the only client. Service chain: 0039 close research → 0040 server on the socket, MCP removed → 0041 CLI client → 0028 in-memory SurrealDB → 0029 code stats, outline, graph → 0033 CLI `stats` via the service. Operator commits between tasks. Next: user approves the batch, then 0039. Later: 0036 background service, 0037, 0030, 0027. Release 0.5 is 0038 → 0034 → 0032. opencode and Claude Code both connect to the current MCP (checked 2026-11-10).

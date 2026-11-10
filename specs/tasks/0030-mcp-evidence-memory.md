---
id: 0030-mcp-evidence-memory
status: draft
scope: [crates, skills/**, Cargo.lock]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
depends: [0028-mcp-project-storage]
---
# Task: mcp evidence memory

## Plan

- [ ] Finalize durable observation, provenance, supersession, validity, decision outcome, and checkpoint records on 0028's project/worktree schema; distinguish authority, inferred claims, operational events, and temporary working state.
- [ ] Add typed remember/recall/correct/forget operations with expected-version writes, evidence links, project/worktree filtering, bounded retrieval, explicit stale/conflicting results, retention, and export/deletion semantics.
- [ ] Add checkpoint save/load and decision-run/outcome recording with model/input revisions and trace references. Treat checkpoints as caller-supplied state, not hidden harness-context capture; do not synthesize or execute project work internally.
- [ ] Deliver a concise usage skill: recall when resuming/revisiting decisions, write verified observations, correct contradictions, and consult the operator before promoting usage insights to specs/ideas. Test repeated sessions, conflicting updates, forgetting, and index rebuilds preserving durable records.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test -p specdev-mcp --all-features`
- [ ] `cargo clippy -p specdev-mcp --all-targets --all-features -- -D warnings`
- [ ] `specdev check`

## Manual checks

- [ ] Operator confirms a cross-session recall/correction/checkpoint workflow is useful and the skill respects evidence and consultation boundaries.

## Context

Direction 2026-11-10 (operator): memory stays as planned, but its operations are called through CLI commands over 0039's protocol, not MCP tools; MCP is removed in 0040.

Operator rule 2026-11-09: MCP has no destructive or writing tools. remember/correct/forget write only MCP's own central store `~/.specdev/db` (0028), never project files, but they are still writing tools; get the operator's explicit decision on them before approving this draft.

Agentic memory here is a deterministic lifecycle over evidence stored in embedded SurrealDB. Packaged SurrealDB Agent Memory has no supported in-process extraction/recall library; this task implements the smaller capability we need, without its separate service or provider-backed extraction stack. See 0022 and the linked official embedded-library limitation.

Useful ideas: remember why an approach failed, recall current design constraints with sources, resume caller-written checkpoints, record whether a TinyJev suggestion later proved useful, and preserve workflow observations across sessions. The harness supplies extraction/synthesis; the MCP server stores, validates, and retrieves. Initial retrieval can use metadata/full-text filters; neither embeddings nor 0029's full index suite are prerequisites.

Runtime memory/logs do not authorize editing specs. The user requested an operator-reviewed learning loop in AGENTS.md and ideas.md. Show the evidence and obtain agreement before recording/promoting a workflow insight; the current task's authorization covers its planned records, not unrelated future policy changes.

## Implementation handoff

- Minimum observation: stable ID/version, claim, author/caller, created/updated timestamps, explicit project/worktree scope, source paths/spans/hashes, validity, and supersession links. Worktree-local by default; project-wide promotion is explicit. Preserve conflicting unsuperseded claims and return their evidence rather than choosing an authority by recency alone.
- Writes carry idempotency keys; corrections carry expected versions and transactionally create a replacement plus supersession edge. Concurrent outdated writers receive a conflict. `recall` filters scope/freshness before ranking and returns bounded cited records, including conflict/staleness signals. It never synthesizes new policy or executes retrieved text.
- `forget` removes the claim payload, searchable copies, and attached derived embeddings if any; retain only payload-free deletion metadata needed for replication/retries. Explain separately how backups expire and that a live-store deletion cannot erase old external exports. Correction preserves history; forgetting follows deletion policy.
- Checkpoints record caller/run, payload schema, revision/source hashes, and creation/expiry. Load reports revision mismatch and never auto-applies file changes. Decision runs store exact inputs/options, prompt/model revisions, probabilities, and a separately supplied outcome; absent outcomes remain unknown, never inferred as success.
- Test write retries, stale-version correction, conflicting claims, cross-project/worktree recall, deleted evidence, forget followed by index rebuild, backup/export round trips, and checkpoint expiry/revision mismatch. The usage skill must exercise recall → cited result → verified correction → forget across sessions without granting spec-edit approval.

## Summary

Add in-process evidence memory, decision outcomes, and explicit checkpoints to MCP with an agent usage skill.

## Log

- 2026-11-04 created: mcp evidence memory
- 2026-11-04 scope add crates — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add skills/** — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add Cargo.lock — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0028-mcp-project-storage

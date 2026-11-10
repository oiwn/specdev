---
id: 0037-mcp-spec-index-overlap
status: draft
scope: [crates/mcp, Cargo.lock, docs/mcp.md]
created: 2026-11-09
source: User 2026-11-09: split spec search and task scope overlap out of 0029
depends: [0032-release-050]
---
# Task: mcp spec index overlap

## Plan

- [ ] Index spec sections and links into 0028's central store, keyed by project id: one record per Markdown heading section in `specs/` and open task files (path, heading path, span, text), parsed with comrak the way the CLI's `md` module does; refresh by mtime + size like 0029.
- [ ] Add `spec_search(query, limit)`: full-text search over sections, returning path, heading, span, and a short excerpt, with freshness info.
- [ ] Add `scope_overlap(tasks?)`: exact overlap of declared scopes between open tasks, reusing the CLI's scope semantics (exact paths, directory prefixes, `glob` with `require_literal_separator`); return witnesses (files matched by both) and unresolved patterns, never a "safe to run in parallel" claim.
- [ ] Fixtures: identical files, directory vs child, glob vs existing path, two globs, planned files that don't exist yet, disjoint tasks. Measure index time on this repo.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test --workspace --all-features`
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- [ ] `specdev check`

## Manual checks

- [ ] Operator compares `spec_search` and `scope_overlap` answers with direct search on this repo's specs and open drafts.

## Context

Direction 2026-11-10 (operator): stays as planned, but `spec_search` and `scope_overlap` become service operations called through CLI commands over 0039's protocol, not MCP tools; MCP is removed in 0040.

Split from 0029 steps 6–7 on 2026-11-09 so the code index lands as one commit. Comes after release 0.5 (operator 2026-11-09). Use cases: before concurrent work, see which open tasks claim the same files; when revisiting a restriction, find the spec decision with a citation.

0029's handoff applies: overlap of existing files gives witnesses, not proof that future globs are disjoint; shared dependencies are not automatically unsafe; results carry freshness and are bounded. 2026-11-04 baseline: drafts 0028/0029/0030 all claimed `crates`/`Cargo.lock`, which shows broad draft scopes, not a conflict algorithm. Scope parsing must not pull service or DB types into shared code; reuse by copying the small matcher if a shared crate is not worth it. Read-only tools; no embeddings.

## Summary

Add spec section search and task scope overlap tools to MCP on top of the central index.

## Log

- 2026-11-09 created: mcp spec index overlap
- 2026-11-09 set source User 2026-11-09: split spec search and task scope overlap out of 0029
- 2026-11-09 set depends 0029-mcp-code-spec-indexes
- 2026-11-09 scope add crates/mcp — spec section index, spec_search and scope_overlap tools
- 2026-11-09 scope add Cargo.lock — spec section index, spec_search and scope_overlap tools
- 2026-11-09 scope add docs/mcp.md — spec section index, spec_search and scope_overlap tools
- 2026-11-09 set depends 0032-release-050

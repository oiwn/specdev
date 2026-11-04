---
id: 0029-mcp-code-spec-indexes
status: draft
scope: [crates, Cargo.lock]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
depends: [0027-ast-stats-application-research, 0028-mcp-project-storage]
---
# Task: mcp code spec indexes

## Plan

- [ ] Implement revision/hash-aware task and file snapshots, with exact task scope overlap respecting globs/subtrees and explicit worktree identity; return task IDs, shared paths, and source evidence.
- [ ] Add only AST/symbol applications justified by 0027: qualified names, signatures, docstrings, spans, and evidence-qualified references. Parse Markdown via the shared parser; index spec sections and links with stable source locations.
- [ ] Expose typed overlap, symbol lookup, and spec search tools with bounded results and freshness metadata. Compare file/section/full-text retrieval against the established baselines; wrong-project or stale results must be visible/refused.
- [ ] Support incremental refresh, branch switches, deletions, and complete index rebuilds without losing durable memory. Evaluate graph-expanded impact as advisory evidence; keep vector retrieval behind a separate measured proposal with an embedding model contract.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test -p specdev-core -p specdev-mcp --all-features`
- [ ] `cargo clippy -p specdev-core -p specdev-mcp --all-targets --all-features -- -D warnings`
- [ ] `specdev check`

## Manual checks

- [ ] Operator reviews real task overlaps and source/spec lookup results against direct search, including worktree/branch changes.

## Context

User wants a useful file graph for overlapping tasks and an index of function names/docstrings. Concrete ideas: before concurrent work, identify overlapping declared scopes; before editing a function, find its definition/docs and related task evidence; when revisiting a restriction, find the historical spec decision with citations.

Storage is 0028 and parser/application evidence is 0027. Exact overlap is deterministic; two tasks sharing a dependency are not automatically unsafe. syn alone cannot reliably resolve Rust calls/types across crates, so do not label syntax references as a complete call graph. Shared-core parsing should not import service/DB types.

Semantic queries such as “where do unsafe stage moves get rejected?” may help, but require separate embeddings and top-k evaluation. Initial useful scope is exact/structural/full-text retrieval. Do not pull an embedding model into the CLI or treat database vector support as proof of retrieval quality.

## Summary

Add fresh project-scoped task overlaps, symbol/docstring lookup, and cited spec indexes to MCP.

## Log

- 2026-11-04 created: mcp code spec indexes
- 2026-11-04 scope add crates — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add Cargo.lock — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0027-ast-stats-application-research, 0028-mcp-project-storage

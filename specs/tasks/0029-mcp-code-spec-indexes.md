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

## Implementation handoff

- Operator accepted the 0022 handoff on 2026-11-04: retrieval usefulness evaluation belongs here, informed by 0027. Exact lookup anchors and synthetic graph fixtures are baselines, not evidence that indexed or semantic retrieval improves agent work.
- Research baseline, 2026-11-04: exact-entry intersection of CLI JSON scopes for 0023/0024/0025/0028/0029/0030 found 0023/0024 share `Cargo.toml`, `Cargo.lock`, `crates`, and `README.md`; 0028/0029/0030 share `crates`/`Cargo.lock`. This demonstrates broad draft overlap, not a general glob algorithm or permission for concurrency. Narrow scopes first.
- Proposed tools: `scope_overlap`, `symbol_lookup`, `spec_search`, and explicit `index_refresh`/`index_status`, all with project/worktree identity. Bound queries by result count and bytes, use stable ordering/pagination, and return source hash/span, revision, generation, and freshness with every hit.
- Overlap fixtures: identical files, parent directory versus child, glob versus existing path, two globs, nonexistent planned files, exclusion semantics actually supported by specdev, and disjoint worktrees. Reuse core scope semantics. Existing file expansion yields witnesses, not a proof of disjoint future globs; return unresolved patterns explicitly rather than claim safety.
- Start with deterministic scope matching and Rust definitions/docs plus Markdown sections from the shared parser. Shared dependencies/syntax references are advisory relationships; no complete call graph or automatic authorization for parallel execution. The parallel-task policy remains a separate design.
- Before returning evidence as current, validate its source hash/generation; deletion or mismatch returns stale/incomplete status or refreshes it. Refresh builds a replacement generation and publishes it atomically; failed parsing leaves explicit per-file errors rather than silently retaining current-looking old records. Rebuild must preserve durable memory.
- Use 0027's held-out lookup cases and direct-search baseline. Evaluate cited-source recall at k=5, misses, wrong-project/stale hits, latency, and agent effort. Initial implementation excludes embeddings; semantic retrieval needs a separate operator-reviewed proposal with model/license/dimensions, resource costs, and improvement over full-text results.

## Summary

Add fresh project-scoped task overlaps, symbol/docstring lookup, and cited spec indexes to MCP.

## Log

- 2026-11-04 created: mcp code spec indexes
- 2026-11-04 scope add crates — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add Cargo.lock — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0027-ast-stats-application-research, 0028-mcp-project-storage

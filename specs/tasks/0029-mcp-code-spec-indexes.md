---
id: 0029-mcp-code-spec-indexes
status: draft
scope: [Cargo.lock, crates/mcp, docs/mcp.md]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
depends: [0028-mcp-project-storage]
---
# Task: mcp code spec indexes

## Plan

- [ ] Move the syn stats engine (`crates/cli/src/stats.rs`) into `crates/mcp/src/code/`; syn and proc-macro2 become MCP dependencies. Read `[stats.rust]` thresholds from the project's `specdev.toml`. The CLI copy stays until 0033 removes it.
- [ ] Store code records keyed by project id in 0028's central SurrealDB: `file` (path, mtime, size, parse error) and `item` (kind, qualified name, signature, doc comment, span, metrics). Keep owned summaries only; syn trees are not `Send`.
- [ ] Add name-based syntactic edges with RELATE (`contains`, `impl_for`, `uses`), labeled as syntax relations, not a type-resolved graph.
- [ ] Refresh at request time: list files (`git ls-files -co --exclude-standard` in git, else a walk skipping `target/` and `.git/`), compare mtime + size, re-parse only changed files, delete vanished ones, record per-file parse errors.
- [ ] Expose read-only tools with bounded results and freshness info: `code_stats` (replaces CLI `stats`), `code_outline`, `symbol_lookup`, `code_hotspots`. The project comes from 0035's automatic identity; no path argument per call.
- [ ] Measure cold build, warm refresh, binary size, and RSS on this repo and one larger Rust project; update `docs/mcp.md`.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test --workspace --all-features`
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- [ ] `specdev check`

## Manual checks

- [ ] Operator reviews real task overlaps and source/spec lookup results against direct search, including worktree/branch changes.

## Context

User wants a useful file graph for overlapping tasks and an index of function names/docstrings. Concrete ideas: before concurrent work, identify overlapping declared scopes; before editing a function, find its definition/docs and related task evidence; when revisiting a restriction, find the historical spec decision with citations.

Operator decisions 2026-11-09: syn AST work moves from CLI to MCP (CLI `stats` removed in 0033, no thin client); the code index and cached stats live in SurrealDB; freshness is mtime + size per file, re-parsed at request time; ~100 MB MCP binary and ~2 GB total with TinyJev are acceptable. 0027's usefulness research runs against these tools and no longer blocks this task. Spec search and scope overlap moved to 0037 on 2026-11-09; their handoff notes below apply there.

Storage is 0028. Exact overlap is deterministic; two tasks sharing a dependency are not automatically unsafe. syn alone cannot reliably resolve Rust calls/types across crates, so do not label syntax references as a complete call graph. Shared-core parsing should not import service/DB types.

Semantic queries such as “where do unsafe stage moves get rejected?” may help, but require separate embeddings and top-k evaluation. Initial useful scope is exact/structural/full-text retrieval. Do not pull an embedding model into the CLI or treat database vector support as proof of retrieval quality.

## Implementation handoff

- Operator accepted the 0022 handoff on 2026-11-04: retrieval usefulness evaluation belongs here, informed by 0027. Exact lookup anchors and synthetic graph fixtures are baselines, not evidence that indexed or semantic retrieval improves agent work.
- Research baseline, 2026-11-04: exact-entry intersection of CLI JSON scopes for 0023/0024/0025/0028/0029/0030 found 0023/0024 share `Cargo.toml`, `Cargo.lock`, `crates`, and `README.md`; 0028/0029/0030 share `crates`/`Cargo.lock`. This demonstrates broad draft overlap, not a general glob algorithm or permission for concurrency. Narrow scopes first.
- Proposed tools: `scope_overlap`, `symbol_lookup`, `spec_search`, and explicit `index_refresh`/`index_status`, all with project/worktree identity. Bound queries by result count and bytes, use stable ordering/pagination, and return source hash/span, revision, generation, and freshness with every hit.
- Overlap fixtures: identical files, parent directory versus child, glob versus existing path, two globs, nonexistent planned files, exclusion semantics actually supported by specdev, and disjoint worktrees. Reuse core scope semantics. Existing file expansion yields witnesses, not a proof of disjoint future globs; return unresolved patterns explicitly rather than claim safety.
- Start with deterministic scope matching and Rust definitions/docs plus Markdown sections from the shared parser. Shared dependencies/syntax references are advisory relationships; no complete call graph or automatic authorization for parallel execution. The parallel-task policy remains a separate design.
- Before returning evidence as current, validate its mtime + size (operator choice over hashing, 2026-11-09); deletion or mismatch returns stale/incomplete status or refreshes it. Refresh builds a replacement generation and publishes it atomically; failed parsing leaves explicit per-file errors rather than silently retaining current-looking old records. Rebuild must preserve durable memory.
- Use 0027's held-out lookup cases and direct-search baseline. Evaluate cited-source recall at k=5, misses, wrong-project/stale hits, latency, and agent effort. Initial implementation excludes embeddings; semantic retrieval needs a separate operator-reviewed proposal with model/license/dimensions, resource costs, and improvement over full-text results.

## Summary

Move Rust AST stats into MCP with a SurrealDB-backed code index (symbols, docs, metrics, syntax relations) and read-only code tools.

## Log

- 2026-11-04 created: mcp code spec indexes
- 2026-11-04 scope add crates — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add Cargo.lock — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0027-ast-stats-application-research, 0028-mcp-project-storage
- 2026-11-09 set depends 0028-mcp-project-storage
- 2026-11-09 scope add crates/mcp — syn engine, SurrealDB code index, and tools live in the MCP crate; document the tools
- 2026-11-09 scope add docs/mcp.md — syn engine, SurrealDB code index, and tools live in the MCP crate; document the tools
- 2026-11-09 scope rm crates — narrowed to crates/mcp

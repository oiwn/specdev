---
id: 0029-mcp-code-spec-indexes
status: ready
scope: [Cargo.lock, crates/server, docs/server.md, crates/cli/src/main.rs, crates/cli/src/code.rs, crates/cli/tests/cli.rs]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
grade: huge
depends: [0028-mcp-project-storage]
---
# Task: mcp code spec indexes

## Plan

- [ ] Copy the syn stats engine (`crates/cli/src/stats.rs`: `analyze`, `visit_file`, `FnVisitor`, the report types) into `crates/server/src/code/`; syn and proc-macro2 become server dependencies. Read `[stats.rust]` thresholds from the project's `specdev.toml`. The CLI copy stays until 0033 removes it.
- [ ] Extend it with an outline visitor (items: kind, qualified name, signature, doc comment, span, metrics) and a call-edge visitor (caller item to callee name). Keep owned summaries only; syn trees are not `Send`.
- [ ] Store records keyed by project id in 0028's in-memory SurrealDB: `file` (path, mtime, size, parse error), `item`, and `calls` edges, labeled as syntax relations, not a type-resolved graph.
- [ ] Refresh at request time under one lock per project: list `.rs` files (`git ls-files -co --exclude-standard`, else a walk skipping `target/` and `.git/`), compare mtime + size, re-parse only changed files on `spawn_blocking`, delete vanished ones, record per-file parse errors. Concurrent requests wait for one refresh.
- [ ] Endpoints `POST /v1/code/stats` (`{paths?}`, today's report shape), `/v1/code/outline` (`{path}`), and `/v1/code/graph` (`{name, direction: callers|callees, depth ≤ 3}`, `approximate: true`). Paths are root-relative and checked to stay inside the root. CLI commands `specdev code outline` and `specdev code graph` through 0041's client.
- [ ] Tests: cache hit, refresh after an edit, deletion, parse error, two concurrent requests parse once (refresh counter in status), path escape rejected. Measure cold and warm refresh and RSS on this repo; update `docs/server.md`.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build --workspace`
- [ ] `cargo test --workspace`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `specdev check`

## Manual checks

- [ ] Operator compares `specdev code outline` and `specdev code graph` answers on this repo with direct search.

## Context

Direction 2026-11-10 (operator): the index stays as planned, but the four tools become service operations called through CLI commands over 0039's protocol, not MCP tools; MCP is removed in 0040. The CLI keeps `specdev stats` as a client of the service, so 0033 (removing it) is parked in `tmp/tasks/` and the "no thin client" decision below is superseded. 0027's findings decide which operations come first.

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
- 2026-11-10 scope rm crates/mcp — renamed in 0040
- 2026-11-10 scope rm docs/mcp.md — renamed in 0040
- 2026-11-10 scope add crates/server — code index endpoints and CLI code commands
- 2026-11-10 scope add docs/server.md — code index endpoints and CLI code commands
- 2026-11-10 scope add crates/cli/src/main.rs — code index endpoints and CLI code commands
- 2026-11-10 scope add crates/cli/src/code.rs — code index endpoints and CLI code commands
- 2026-11-10 scope add crates/cli/tests/cli.rs — code index endpoints and CLI code commands
- 2026-11-10 set grade huge
- 2026-11-10 draft approved: Approved 0039, 0040, 0041, 0028, 0029, 0033: close the protocol research on HTTP+JSON over a user-only Unix socket; replace MCP with an axum specdev-server on that socket (status, decide) and a shared specdev-api crate; add the CLI service feature (default on) with service status and decide; add the in-memory SurrealDB cache; move code stats, outline, and call graph to the server with CLI commands; make specdev stats a service call and drop syn from the CLI; scopes as listed in each task file.
- 2026-11-10 advance draft → ready
- 2026-11-10 scope approved: Cargo.lock, crates/server, docs/server.md, crates/cli/src/main.rs, crates/cli/src/code.rs, crates/cli/tests/cli.rs

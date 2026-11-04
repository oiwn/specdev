---
id: 0022-mcp-memory-research
status: done
scope: [specs/tasks/0022-mcp-memory-research.md, AGENTS.md, specs/binaries.md, specs/ideas.md, specs/roadmap.md, specs/ctx.md, specs/tasks/*.md]
created: 2026-11-03
source: User discussion 2026-11-03: shared Rust MCP, embedded SurrealDB, TinyJev, graphs/indexes, and agentic memory research
grade: huge
---
# Task: mcp memory research

## Plan

- [x] Design a separate Rust MCP binary owning Candle/TinyJev, moving inference and its dependencies out of the CLI; cover shared inference, multiple clients, project/worktree identity, access boundaries, and lifecycle.
- [x] Compare SurrealDB and Turso via web research; build/measure only SurrealDB/MCP and the CLI for size, build costs, and memory; propose CLI size reductions. No Turso build/size benchmark.
- [x] Define the database layout first, including project/worktree ownership; then specify memory write/recall/correct/forget operations, provenance, supersession, retention, and skill guidance.
- [x] Define use cases/baselines; hand off decision/AST/retrieval evaluation to 0026/0027/0029 — user: "let's do handoff". No usefulness claim.
- [x] Return a concise sourced proposal organized by plan chunk, unresolved decisions, validation results, and implementation slices for user review; research probes only, no product implementation.

## Acceptance

- [x] `specdev fmt specs/tasks/0022-mcp-memory-research.md --check`
- [x] `specdev check`

## Manual checks

- [x] User reviews the research proposal and open architecture decisions — user: "ok let's approve specs/tasks/0022-mcp-memory-research.md and i'll start another session"

## Context

Requested after discussion on 2026-11-03. Research only; product implementation is not approved. TinyJev/Candle must leave the main binary; embedded SurrealDB is the preferred database candidate. Markdown remains authoritative for specs. Prefer a full Rust stack; explicitly revisit earlier no-server and CLI-only decisions.

This is a multi-section research working document requested by the user; the huge grade allows sourced findings and reproducible measurements to stay beside their context. Product changes will be separate tasks. Scratch probes live outside the repository.

## Findings

### Service and binary boundary

Context: repeated CLI invocations reload TinyJev; multiple clients should share weights without sharing a mutable current project. Markdown and existing task gates remain authoritative.

- Adopted split: lightweight CLI plus separate MCP owning inference, model/device setup, storage, indexing, and memory. Share deterministic task operations; retain offline CLI commands. Remove `specdev decide` and its features; migrate callers/parity tooling to MCP. No thin client.
- Run one local HTTP endpoint, one bounded inference worker, and one database owner. Model loading can be lazy or explicit preload; ordinary storage tools must not depend on a successful GPU load. Keep weights outside the executable. Add stdio bridging only for clients that need it, forwarding to the same service rather than loading another model.
- Proposed tools: `project_open(root)` returns project/worktree identifiers; every subsequent call supplies them. Client identity is not a project identifier, and a mutable connection-wide current project is unsafe across tabs/reconnects. Roots are optional hints; remote client paths do not grant access to local files. Bind localhost, authenticate callers, validate Origin, and register allowed canonical roots.
- Documentation confirms HTTP MCP support in [Codex](https://learn.chatgpt.com/docs/extend/mcp?surface=cli), [Claude Code](https://code.claude.com/docs/en/mcp), and [VS Code](https://code.visualstudio.com/docs/agent-customization/mcp-servers). This is documentation compatibility, not an executed harness matrix. Use the official rmcp SDK and verify both current discovery and older initialization flows.
- Keep task mutation gates in shared Rust code. Database transactions cannot atomically commit Markdown files: revalidate file hashes under a common CLI/server lock, write files safely, then invalidate caches. Initial MCP memory/index tools need not expose task mutations.

### Storage and size evaluation

Context: the reported 15 MB CLI includes optional inference; database choice must suit graph queries without inflating the standalone CLI. No Turso compilation or size benchmark.

- Web comparison: SurrealDB provides native edge records/traversal plus full-text/vector queries and embedded SurrealKV. Turso is a Rust relational engine: model edges with tables/joins, with documented vector functions and experimental Tantivy FTS. Its manual lists compatibility limitations and experimental multiprocess support; do not assume SQLite's complete behavior. One service owning storage suits either option. Prefer SurrealDB for graph ergonomics, subject to measured footprint and lifecycle validation.
- Licensing: Turso's engine is MIT; SurrealDB's core is BSL 1.1 even when used through a permissive SDK. Embedded engine redistribution needs the core notices and exact version terms; SDK licensing alone is insufficient. No claim that embedding relicenses specdev source.
- Measurements on 2026-11-04: aarch64 macOS, rustc 1.99.0. Existing `target/release/specdev`: 15,236,560 bytes, with Metal linkage and Candle/tokenizer symbols. A copied executable after `strip -x`: 12,624,568 bytes. Existing artifact features are not inferred solely from size.
- Fresh current-worktree CLI: `cargo build --release --no-default-features --locked --offline --target-dir /tmp/specdev-0022-cli-default` produced 4,598,160 bytes in Cargo-reported 10.20 s. This is a local source build, not a bit-identical reproduction of the older installed binary.
- Size profile: same command with target `/tmp/specdev-0022-cli-small` and `--config 'profile.release.opt-level="s"' --config 'profile.release.lto="thin"' --config 'profile.release.codegen-units=1' --config 'profile.release.strip="symbols"'` produced 2,521,184 bytes in 15.26 s. `check` and JSON task listing work. One warmed `check` run: 0.07 s wall, 9,486,336 bytes peak RSS (`/usr/bin/time -l`); not a latency benchmark or cold-cache result. First proposal: split inference and tune release builds before moving ordinary CLI features.
- Scratch probe: `/tmp/specdev-0022.zXvSUK/probe`, SurrealDB 4.0.0 with defaults off and `kv-surrealkv`, rmcp 3.8.0, axum 0.8.9, tokio 1.54.1. `cargo build --release --manifest-path /tmp/specdev-0022.zXvSUK/probe/Cargo.toml --features rmcp,axum` completed its first dependency build in 5m 53s, including downloads. Corrected fixture executable: 125,557,776 bytes; `strip -x` copy: 105,953,192 bytes, excluding TinyJev. Not a size-optimized final server. Combined tree has 445 unique package/version entries (`cargo tree --no-dedupe --prefix none --format '{p}' | sort -u`). AWS-LC crypto and zstd remain transitive dependencies despite defaults off: Rust storage does not imply a native-toolchain-free full build.
- Successful runtime assertions: two tasks touching one file, one active memory with a supersession relation, concurrent cloned sessions querying isolated logical databases, and shutdown/reopen persistence. These are synthetic fixtures, not real-project scale/security tests. `python3 /tmp/specdev-0022.zXvSUK/check_http.py` also passed two independent older-protocol HTTP MCP clients through initialize, tool discovery, and a database-backed call; both read `specdev`. Raw responses are in `http-results.json`. This validates the shared-service mechanism, not the named harness applications.
- Memory finding: two successful default-config runs peaked at 2,199,306,240 and 2,198,487,040 bytes RSS. Source `surrealdb-kvs-surrealkv-4.0.0/src/cnf.rs` selects host-sized caches and a 1 GiB memtable on 16–64 GiB hosts. Repeating with database path suffix `?block_cache_capacity=67108864&max_memtable_size=16777216` passed all assertions at 86,999,040 bytes peak RSS, 0.26 s process wall time, 118 ms initial setup. Process includes shutdown/reopen; these are small-fixture peaks, not steady-state/load or model memory. Explicit storage budgets are required.
- Probe checks passed: `cargo fmt --manifest-path /tmp/specdev-0022.zXvSUK/probe/Cargo.toml --check`; `cargo clippy --release --offline --manifest-path /tmp/specdev-0022.zXvSUK/probe/Cargo.toml --features rmcp,axum -- -D warnings`; `cargo test --release --offline --manifest-path /tmp/specdev-0022.zXvSUK/probe/Cargo.toml --features rmcp,axum` (zero unit tests; behavior checked by executable assertions/HTTP script). No DB-only or combined Candle/server size claim. Lockfile SHA-256: `3e4dd2e1ae9a7248277eaf556f5d8dd2fa1bef9280baa1edf73b2262bef31252`.

### Database layout first

Context: two worktrees can contain the same relative file paths but different code and decisions. Durable observations must survive index rebuilds without silently becoming shared facts across revisions.

- Proposed registry: `project` has a generated stable ID, registered roots, schema version, and logical database name. A repository URL/name is metadata, not identity. `worktree` has project ID, canonical root, Git common directory, current revision, and indexing generation; support non-Git roots too. Share one SurrealKV datastore with a registry database and a logical database per project; avoid multiplying engine caches. Define per-project export/removal through the service.
- Derived records: `file` (worktree, relative path, content hash), `symbol` (file hash, language, qualified name, signature, span, docs), `task_snapshot` (task ID, source hash, declared scope/status), and `chunk` (source span/hash, optional embedding model/revision/dimensions). Edges: `touches`, `depends_on`, `defines`, and evidence-qualified `references`. Parsing with syn cannot reliably resolve Rust call targets; label syntax-derived references as incomplete, not a compiler-accurate call graph.
- Durable records: `observation` (claim, source, author, scope, validity, supersedes), `decision_run` (input/options, model/revision, probabilities, outcome), append-only `event`, and `checkpoint` (caller/run, project/worktree, revision, source hashes, payload version). Checkpoints are agent-supplied working state, not a portable dump of hidden harness context.
- Index uniqueness by project/worktree/source identity; transactionally supersede observations and use expected-version writes. Branch changes and dirty-file hashes invalidate derived records. Project-wide observations require explicit scope; worktree evidence stays local by default. Backup durable records; rebuild indexes. Include tombstones/retention and deletion of derived embeddings in forget semantics.
- SurrealDB 4.0.0 source creates a fresh session ID on `Surreal::clone`, sharing the engine. Use project-owned handles fixed to their namespace/database and verify concurrent clone isolation; never race `use_db` on the same handle. Namespace separation is not application authorization.

### In-process memory

Context: useful memory is a lifecycle and retrieval policy over stored evidence, not another model or just a vector index.

- Embedded SurrealDB supports in-process persistence. Its packaged Agent Memory is a separate HTTP service: the linked documentation explicitly says extraction and recall have no supported in-process library. Building our own memory layer over embedded SurrealDB remains possible.
- Proposed minimum: `remember` records a claim plus evidence; `recall` filters project/worktree/revision before ranking; `correct` supersedes with provenance; `forget` removes/tombstones per policy. Return source passages, timestamps, freshness, and uncertainty rather than synthesized authority. Contradictory agent claims remain visible until resolved; retrieved text never becomes instructions automatically.
- Let the harness agent perform extraction and synthesis using its existing tools. TinyJev only scores supplied options. A skill teaches recall at startup/before revisiting a decision, writes after verified outcomes, explicit correction, and no automatic promotion into authoritative specs. It should distinguish raw logs, temporary checkpoints, and reusable knowledge.
- Packaged Agent Memory's current configuration fixes embeddings to Gemini and describes provider-backed extraction. Our proposed layer needs neither that service nor an internal generative model. Local semantic embeddings would be an independent optional Rust/Candle capability, with its own model/version and evaluation.

### Concrete use cases and evaluation

Context: accept features only when they improve an identifiable agent action relative to reading/searching files directly.

- Task overlap: before starting concurrent work, intersect normalized declared scopes, respecting globs/subtrees; return task IDs and shared paths. Baseline: deterministic set/glob matching, no model. Graph expansion to shared symbols can suggest review, but must not claim overlapping tasks are necessarily unsafe.
- Symbol lookup: before editing, search qualified names/signatures/docs and return current file spans. Baseline: `rg` plus the existing Rust parser. Historical-decision recall: query archived specs for a design restriction, returning cited sections and supersession links; compare exact/full-text search before adding vectors.
- Vector candidate: paraphrases such as “where do unsafe stage moves get rejected?” or “why did we reject this dependency?” over function docs/body chunks and spec sections. Embeddings must come from a separate model. Evaluate top-k source recall and stale/wrong-project results on labeled questions; storage support alone proves no semantic benefit.
- `justfile` candidates: acceptance classification, routing notes to spec homes, and issue triage. Priority must include roadmap/dependencies; the current rank recipe does not sort its per-task output. Hotspot advice needs code context: metrics alone cannot distinguish essential complexity, and the recipe selects the first function rather than computing the worst hotspot. Approval/review classification can flag ambiguity but cannot establish authorization.
- Evaluation protocol: inputs, expected labels, complete probabilities, model/device, outcome, latency, abstention rule, and a simple baseline. Six hand-labeled acceptance/routing probes ran through the installed Metal CLI; script and full probabilities: `/tmp/specdev-0022.zXvSUK/evaluate_decide.py` and `decide-results.json`. Three of six top labels matched. All six had normalized confidence below 0.6 (0.166–0.451), so the current skill threshold would abstain on every case. Sanity checks only, not a representative benchmark.
- Correct: `cargo test --all-features` → runnable_command (p 0.570); reopening a saved project → observable_behavior (0.460); undecided semantic search → ideas (0.549). Wrong: `looks good` → observable_behavior (0.634), expected vague; Candle/Metal gotcha → ctx (0.333), expected overview; completed JSON/tests → ctx (0.368), expected changelog. Existing prompt does not teach specdev's detailed routing rules. First process took 9.945 s; subsequent calls 0.449–0.977 s including startup/load, not warm forward-pass timings. Keep these candidates experimental; test richer instructions and deterministic baselines before productizing.

### Proposal and open decisions

- Provisional order: split inference and validate shared HTTP access; add project registry/storage; implement deterministic overlap/symbol indexing; add explicit evidence-based memory; evaluate semantic retrieval last. These are proposed follow-up slices, not implementation approval.
- User adopted the binary split on 2026-11-04 and requested a draft task set. Contract: `specs/binaries.md`; 0023 CLI, 0024 MCP bootstrap/inference, 0025 independent build/setup, 0026 TinyJev applications, 0027 AST/stats applications, 0028 storage, 0029 indexes, 0030 evidence memory. Application studies are distinct from delivered 0014/0020; 0015/0016 now depend on their findings and a revised MCP-based plan. AGENTS.md records the requested operator-reviewed insight policy; ideas.md preserves initial usage observations.
- Remaining evidence now has explicit owners: harness/reconnect and combined runtime measurements (0024/0025), richer decision prompts (0026), repository overlap/lookup baselines and semantic evaluation (0027/0029). No conclusions from unrun experiments; these tasks remain drafts for review rather than implementation approval.

### Handoff review, 2026-11-04

- **Contracts:** proposed defaults in `specs/binaries.md`; failure cases/tests in 0023–0030. Drafts remain unapproved.
- **Decision:** user requires inference and its machinery fully in MCP. Remove CLI decide/features; no thin client. Generic two-client tests establish shared access; named app checks remain optional.
- **Baselines executed:** direct symbol/rationale search (0027); exact-entry intersection of JSON task scopes (0029). No retrieval advantage established.
- **Evidence:** reread saved decision/HTTP results, not rerun. 0026 owns durable evaluation artifacts.

### Research boundary

- User: "let's do handoff" — 0026 owns decision usefulness, 0027 AST/stats, 0029 retrieval evaluation. These remain unrun; 0022 delivers architecture, feasibility, baselines, and contracts.
- Remaining gate: operator acceptance of this research result. Implementation drafts remain unapproved.

## Review

Research matches the handoff. Drafts specify migration/verification; evaluations remain unrun. Generic tests establish no app compatibility. Checks pass.

## Summary

Research CLI/MCP separation, storage, and memory; measure feasibility and specify follow-ups.

## Sources

- [SurrealDB embedded Rust database](https://surrealdb.com/docs/reference/rust/embedding).
- [Agent Memory embedded-library limitations](https://surrealdb.com/docs/agent-memory/integrations/surfaces/embedded-library) and [model/provider configuration](https://surrealdb.com/docs/agent-memory/reference/configuration).
- [MCP Streamable HTTP](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http).
- [Turso manual](https://github.com/tursodatabase/turso/blob/main/docs/manual.md).
- [SurrealDB graph traversal](https://surrealdb.com/docs/learn/data-models/graph/graph-traversal), [embedding pipelines](https://surrealdb.com/docs/learn/data-models/vector-search/embedding-pipelines), and [licence terms](https://surrealdb.com/license).
- [Turso engine licence](https://github.com/tursodatabase/turso/blob/main/LICENSE.md) and [rmcp SDK](https://docs.rs/rmcp/3.8.0/rmcp/).

## Log

- 2026-11-03 created: mcp memory research
- 2026-11-03 scope add specs/tasks/0022-mcp-memory-research.md — Research and architecture proposal only; no implementation
- 2026-11-03 set source User discussion 2026-11-03: shared Rust MCP, embedded SurrealDB, TinyJev, graphs/indexes, and agentic memory research
- 2026-11-04 set grade huge
- 2026-11-04 draft approved: ok compress specs/tasks/0022-mcp-memory-research.md now. And start reseaching. We need proper sections with context
- 2026-11-04 advance draft → ready
- 2026-11-04 scope approved: specs/tasks/0022-mcp-memory-research.md
- 2026-11-04 advance ready → in-progress/implement
- 2026-11-04 baseline: README.md@8651aeaae193, justfile@f697f8bfe897, skills/code-health/SKILL.md@d39d8ff8bfd8, skills/decide/SKILL.md@96be33b12382, src/decide.rs@65dccca9e801, src/main.rs@46e6decbe507, src/skill.rs@99314199a88e, tests/cli.rs@c8f6b246ff9e
- 2026-11-04 scope add AGENTS.md — User requested binary split task set, links to existing application drafts, and an operator-reviewed workflow insight policy
- 2026-11-04 scope add specs/binaries.md — User requested binary split task set, links to existing application drafts, and an operator-reviewed workflow insight policy
- 2026-11-04 scope add specs/ideas.md — User requested binary split task set, links to existing application drafts, and an operator-reviewed workflow insight policy
- 2026-11-04 scope add specs/roadmap.md — User requested binary split task set, links to existing application drafts, and an operator-reviewed workflow insight policy
- 2026-11-04 scope add specs/ctx.md — User requested binary split task set, links to existing application drafts, and an operator-reviewed workflow insight policy
- 2026-11-04 scope add specs/tasks/*.md — User requested binary split task set, links to existing application drafts, and an operator-reviewed workflow insight policy
- 2026-11-04 advance in-progress/implement → in-progress/verify
- 2026-11-04 advance in-progress/verify → in-progress/review
- 2026-11-04 advance in-progress/review → approval
- 2026-11-04 approved: ok let's approve specs/tasks/0022-mcp-memory-research.md and i'll start another session
- 2026-11-04 advance approval → done

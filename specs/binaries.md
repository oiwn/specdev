# CLI and MCP binary split

Agreed direction, 2026-11-04: keep `specdev` a small local CLI for agents and ship `specdev-mcp` separately for persistent inference, embedded storage, indexes, and memory. The measured 2,521,184-byte CLI is a reference build, not a universal cross-platform size guarantee. Evidence and limitations: `tasks/0022-mcp-memory-research.md`.

## Ownership and layout

- Cargo workspace: `crates/cli` (package/binary `specdev`) and `crates/mcp` (package/binary `specdev-mcp`), independently versioned. User clarified two crates during implementation. Deterministic task rules stay in CLI; bootstrap MCP exposes no task tools, so no shared core extraction or duplicate rules are needed now.
- CLI: scaffold, skill installation, inspection, checks, formatting, and structured task operations; useful without an installed/running MCP server. Candle, tokenizer/model download, rmcp, SurrealDB, and service runtime belong outside its dependency tree. Existing AST stats placement is evaluated in 0027; do not move useful CLI operations solely because a larger binary exists.
- MCP: persistent TinyJev/Candle, HTTP transport, project/worktree registry, embedded SurrealDB, derived indexes, evidence memory, and checkpoints. No project command execution, agent launching, git mutation, or internal generative model.
- Operator decision, 2026-11-04: move inference and all supporting machinery fully to MCP. Remove `specdev decide` and CLI inference features; no thin client or fallback. MCP owns model download/cache/loading, tokenization, CPU/Metal setup, decision schemas/rendering and inference recipes. Update caller instructions for the documented breaking change.
- Share structured contracts and deterministic operations, not process-global current directories or current-project state. Every project tool supplies a project/worktree identity; existing task gates apply through shared code if later exposed over MCP.
- CLI and MCP develop, build, install, and release independently. If later MCP task tools need deterministic task operations, extract shared rules then; do not duplicate them or import the CLI binary.

## Build and setup workflow

Task 0025 delivers artifact/release automation and distribution packaging. Bootstrap already documents per-package installation and local service setup. Default workspace builds select only CLI; per-package MCP builds and model preparation are explicit. No runtime Rust compilation or project builds by specdev itself.

CLI releases record target, profile/features, executable bytes, and runtime dependency changes against the small-build baseline. MCP releases separately record executable/model/database sizes, first-load/warm latency, and bounded-memory measurements. Standardized task recipes wrap these commands; packaging 0011/0012 must retain lightweight CLI installation and make MCP opt-in.

## Bootstrap and service state

Weights load lazily unless preload is enabled. Initial model=absent means unloaded, not necessarily missing cache. Successful first inference changes model to ready and increments model_loads; the user verified this through Pi on Metal (911 ms load, 68.8 ms inference).

Start 0024 with SDK-provided protocol behavior and a read-only `server_status` tool for version, capabilities, model state, queue, and degraded components. Current MCP uses `server/discover`; older supported revisions use `initialize` and `ping`. Current 2026-07-28 removed `ping`, so it is not a universal first tool. A protocol response establishes responsiveness; it does not prove model/database readiness. Sources: [discovery](https://modelcontextprotocol.io/specification/2026-07-28/server/discover), [legacy ping](https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/ping), [SDK lifecycle distinction](https://ruby.sdk.modelcontextprotocol.io/server/ping/).

Use one local service for multiple clients, bounded queues, explicit preload/lazy-load choices, graceful shutdown, and independently versioned tool schemas. `server_status` must work with the model absent. Embedded storage is added in 0028; report it as unconfigured until then. Stdio compatibility, if needed, forwards to this service rather than loading another model per client.

## Task sequence

User approved the combined implementation and clarified two crates: CLI 0.4.1 and MCP 0.1.0. 0023/0024 are closed after macOS verification and the user's Pi smoke check. Protocol is modern 2026-07-28, selected explicitly in Pi configuration. Generic clients separately verified shared inference. Project naming rules are documented for implementation with storage in 0028.

- Foundation: combined CLI/workspace and MCP/inference work delivered and archived as 0023/0024.
- Independent delivery: 0025 build/install/setup/release workflow after both binaries exist.
- Applications research can start now: 0026 TinyJev and 0027 syn/AST stats. Existing 0015 ranking and 0016 complexity remain candidate features awaiting this evidence and revised service-based plans.
- Storage: 0028 project/worktree SurrealDB integration after bootstrap, with explicit cache/memtable limits and durable-versus-derived ownership.
- Indexes: 0029 exact scope overlaps, symbol/docstring and spec lookup after storage and AST research. Semantic retrieval remains optional until measured against simpler search.
- Memory: 0030 explicit remember/recall/correct/forget, provenance, checkpoints, decision outcomes, and usage skill after storage. No dependency on the separate hosted Agent Memory product.

## Learning from actual workflows

Show candidate insights and their evidence to the operator first. Record agreed observations in `ideas.md`, with the workflow, observed result, limitation, and possible follow-up. Distinguish a measured fact from a hypothesis; do not promote an experiment into a rule, feature, or task without operator agreement. This policy is also in root AGENTS.md; runtime logs and memory do not authorize changes to specs.

## Proposed defaults for draft review

These make the follow-up tasks concrete; they are recommendations, not recorded operator approval or measured product guarantees.

- **Extraction (0024):** root virtual workspace with CLI and MCP only. CLI retains deterministic operations, formats, skill installation, and offline stats. MCP owns inference, preparation/cache setup, device configuration and inference recipes. Default members exclude MCP. There is no process-global project selection.
- **Migration (0023/0024):** enforce the full-move decision above in default and all-feature CLI builds. Preserve typed decision semantics and complete probabilities in MCP; protocol results replace CLI decision rendering. CLI's other text/JSON/TOON reports stay intact. Migrate inference recipes/skill examples to MCP tooling; retain model-free Rust regression coverage; numerical parity is already established.
- **Delivery (0025):** separately versioned binary artifacts from tagged source. CLI setup never starts MCP or downloads models. Bootstrap migrates current inference recipes, skills and local installer commands; distribution/release paths remain 0025. No crates.io publication is implied.
- **Service (0024):** operator-started HTTP endpoint bound only to 127.0.0.1, without tokens or credentials per operator request. One inference worker, explicit preparation/preload, no download on tool calls. Configurable queue capacity 8 and 30-second deadlines; overflow is retryable, closed/expired queued work is skipped, running kernels finish normally. Status stays responsive. Project root controls belong to later project/storage tools.
- **Identity/storage (0028):** service-local registry with generated project/worktree IDs; reopening a registered canonical root is idempotent. Git common-directory identity suggests linked worktrees but does not merge projects automatically. Non-Git roots work. Use one datastore owner and fixed project sessions; reject a second owner. Start with the measured 64 MiB block cache and 16 MiB memtable settings, then load-test; these do not cap total process/model RSS. Typed APIs only; no raw query tool.
- **Retrieval (0029):** exact/structural/full-text first, no embedding dependency in the initial implementation. Results identify project/worktree, revision, relative path, source hash, span, index generation, and freshness. Known mismatches cannot be returned as current evidence. Scope overlap returns concrete witnesses and unresolved patterns; failure to find an existing file is not proof that future glob scopes are disjoint.
- **Memory (0030):** worktree-local evidence by default; project-wide scope explicit. Harness supplies claims and evidence; service validates, stores, and retrieves. Use expected-version updates and caller idempotency keys for retries. Correction atomically supersedes a record; forgetting removes claim payload and derived copies, leaving only payload-free deletion metadata where needed. Document backup retention separately. Checkpoint load never executes instructions or edits specs.

A client is an application or agent connecting to the MCP service. Verification uses two independent protocol clients plus the requested Pi manual check; generic SDK tests do not prove the complete harness flow. Measurements record platform, features, repeated timings and separate executable/model resources; they do not establish universal latency or RSS limits.

Research handoff accepted by the operator on 2026-11-04: 0022 delivers architecture, feasibility measurements, baseline anchors, and these contracts. Broader usefulness studies belong to 0026 (TinyJev applications), 0027 (AST/stats), and 0029 (retrieval). This boundary does not claim those studies passed or approve implementation drafts.

# CLI and MCP binary split

Agreed direction, 2026-11-04: keep `specdev` a small local CLI for agents and ship `specdev-mcp` separately for persistent inference, embedded storage, indexes, and memory. The measured 2,521,184-byte CLI is a reference build, not a universal cross-platform size guarantee. Evidence and limitations: `tasks/0022-mcp-memory-research.md`.

## Ownership and layout

- Proposed Cargo workspace: `crates/cli` (package/binary `specdev`), `crates/core` (`specdev-core`), and `crates/mcp` (package/binary `specdev-mcp`). Task 0023 finalizes paths and the extraction boundary before moving code. Shared core owns deterministic Markdown/task rules and imports neither binary.
- CLI: scaffold, skill installation, inspection, checks, formatting, and structured task operations; useful without an installed/running MCP server. Candle, tokenizer/model download, rmcp, SurrealDB, and service runtime belong outside its dependency tree. Existing AST stats placement is evaluated in 0027; do not move useful CLI operations solely because a larger binary exists.
- MCP: persistent TinyJev/Candle, HTTP transport, project/worktree registry, embedded SurrealDB, derived indexes, evidence memory, and checkpoints. No project command execution, agent launching, git mutation, or internal generative model.
- Share structured contracts and deterministic operations, not process-global current directories or current-project state. Every project tool supplies a project/worktree identity; existing task gates apply through shared code if later exposed over MCP.
- CLI and MCP develop, build, install, and release independently after the workspace split. Shared-core changes require compatibility review; independent releases do not mean duplicating state rules. If core becomes a separate published crate, plan its publication/version compatibility explicitly.

## Build and setup workflow

Task 0025 delivers commands for rendering/building distributable artifacts, installing each binary, configuring a client, and starting/stopping the service. Proposed workspace defaults build only CLI/core, with per-package MCP commands and opt-in model downloads; confirm this behavior with dependency and build checks. No runtime Rust compilation or project builds by specdev itself.

CLI releases record target, profile/features, executable bytes, and runtime dependency changes against the small-build baseline. MCP releases separately record executable/model/database sizes, first-load/warm latency, and bounded-memory measurements. Standardized task recipes wrap these commands; packaging 0011/0012 must retain lightweight CLI installation and make MCP opt-in.

## Bootstrap and service state

Start 0024 with SDK-provided protocol behavior and a read-only `server_status` tool for version, capabilities, model state, queue, and degraded components. Current MCP uses `server/discover`; older supported revisions use `initialize` and `ping`. Current 2026-07-28 removed `ping`, so it is not a universal first tool. A protocol response establishes responsiveness; it does not prove model/database readiness. Sources: [discovery](https://modelcontextprotocol.io/specification/2026-07-28/server/discover), [legacy ping](https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/ping), [SDK lifecycle distinction](https://ruby.sdk.modelcontextprotocol.io/server/ping/).

Use one local service for multiple clients, bounded queues, explicit preload/lazy-load choices, graceful shutdown, and independently versioned tool schemas. `server_status` must work with the model absent. Embedded storage is added in 0028; report it as unconfigured until then. Stdio compatibility, if needed, forwards to this service rather than loading another model per client.

## Task sequence

- Foundation: 0023 slim CLI/workspace, then 0024 MCP bootstrap/inference. Both have a huge grade because the requested binary-level moves cross existing modules; narrow scopes to the selected crate paths before coding.
- Independent delivery: 0025 build/install/setup/release workflow after both binaries exist.
- Applications research can start now: 0026 TinyJev and 0027 syn/AST stats. Existing 0015 ranking and 0016 complexity remain candidate features awaiting this evidence and revised service-based plans.
- Storage: 0028 project/worktree SurrealDB integration after bootstrap, with explicit cache/memtable limits and durable-versus-derived ownership.
- Indexes: 0029 exact scope overlaps, symbol/docstring and spec lookup after storage and AST research. Semantic retrieval remains optional until measured against simpler search.
- Memory: 0030 explicit remember/recall/correct/forget, provenance, checkpoints, decision outcomes, and usage skill after storage. No dependency on the separate hosted Agent Memory product.

## Learning from actual workflows

Show candidate insights and their evidence to the operator first. Record agreed observations in `ideas.md`, with the workflow, observed result, limitation, and possible follow-up. Distinguish a measured fact from a hypothesis; do not promote an experiment into a rule, feature, or task without operator agreement. This policy is also in root AGENTS.md; runtime logs and memory do not authorize changes to specs.

---
id: 0028-mcp-project-storage
status: draft
scope: [crates, Cargo.lock]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
depends: [0024-mcp-server-bootstrap]
---
# Task: mcp project storage

## Plan

- [ ] Finalize the project/worktree schema from 0022 and `specs/binaries.md`, record exact dependency/license choices, and add embedded SurrealDB/SurrealKV only to MCP. Use one datastore owner, registry database, and logical project databases with schema migrations.
- [ ] Expose typed project registration/list/open/status operations with stable IDs and allowed canonical roots. Pin cloned DB sessions to projects; require project/worktree identity on tools instead of a mutable current project. Test concurrent clients and separate worktrees.
- [ ] Set explicit cache/memtable and request budgets; define storage/upgrade/export/backup/remove behavior. Retain durable events/checkpoints separately from rebuildable task/file/index snapshots; do not duplicate Markdown's authority.
- [ ] Test persistence, migration failure/recovery, isolation, version checks, graceful shutdown, and degraded status when storage cannot open; measure resource use with multiple projects and document configuration.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test -p specdev-mcp --all-features`
- [ ] `cargo clippy -p specdev-mcp --all-targets --all-features -- -D warnings`
- [ ] `cargo build -p specdev --release --no-default-features`
- [ ] `specdev check`

## Manual checks

- [ ] Operator verifies project setup/reopen, independent worktrees, resource budgets, and export/recovery behavior.

## Context

Foundation for usable MCP features: task/file graphs and indexes (0029), provenance memory and decision outcomes, operational events, and agent-supplied checkpoints (0030). These are follow-ups, not all implemented by this storage task. Only typed operations should be exposed to agents; raw unrestricted SurrealQL is not the product interface.

0022's SurrealDB 4.0.0 probe with SDK defaults disabled passed synthetic persistence/isolation/overlap assertions. Host-sized defaults peaked near 2.20 GB RSS; explicit 64 MiB block cache and 16 MiB memtable reduced the fixture to 87 MB. Those are starting probe settings, not a proven production-wide cap. Combined MCP/storage binary was 105.95 MB stripped before Candle. Record startup, actual memory, disk, and scaling separately.

SurrealDB core uses BSL terms; embedded SDK licensing does not cover engine redistribution by itself. Markdown task state remains command-owned. Database transactions do not make file changes atomic: later task mutation exposure needs common CLI/server locking and source-hash revalidation.

## Implementation handoff

- Proposed initial tools: `project_register(root)`, `project_list`, `project_open(project_id, root)`, and `project_status(project_id, worktree_id)`. Registration checks the operator-configured root allowlist; caller-supplied paths do not grant access. Reopening the same canonical root returns stable IDs; relocation and linking another worktree are explicit operations.
- Test canonicalization/symlink escape, non-Git roots, linked Git worktrees, separate repositories with identical relative paths, removed roots, and concurrent callers. IDs and authorization are distinct: a valid worktree ID cannot bypass its registered project/root relationship.
- One owner opens one datastore with fixed project database sessions. Reject a second process owner; test concurrent project reads/writes without shared `use_db` mutation. Start with explicit 64 MiB cache/16 MiB memtable settings and record multi-project RSS/disk growth; model memory is separate.
- Version the registry and each project's schema. Before migration, create a recoverable backup; unknown newer schemas refuse writes. Test interrupted migration/reopen, export/import round trip, project removal, and corrupt/unavailable storage while status remains responsive. Define export/removal service operations without exposing unrestricted queries.
- Persist durable evidence separately from rebuildable indexes. No automatic task writes or common CLI/server filesystem lock in this slice; that lock becomes a prerequisite if task mutation is later proposed. Record exact engine version, notices, and redistribution review before shipping.

## Summary

Add bounded embedded project/worktree storage to MCP with explicit identity, persistence, and recovery contracts.

## Log

- 2026-11-04 created: mcp project storage
- 2026-11-04 scope add crates — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add Cargo.lock — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0024-mcp-server-bootstrap

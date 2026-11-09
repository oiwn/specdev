---
id: 0028-mcp-project-storage
status: draft
scope: [Cargo.lock, crates/mcp, docs/mcp.md]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
depends: [0035-mcp-project-identity]
---
# Task: mcp project storage

## Plan

- [ ] Add embedded SurrealDB with the SurrealKV engine to MCP only; record the exact version, features, and license notes (BSL core) in Findings.
- [ ] One central datastore for the whole server at `~/.specdev/db` (`SPECDEV_HOME` moves `~/.specdev`, `SPECDEV_DATA_DIR` moves only the db). Each project is a `project` record keyed by 0035's project id (name, trusted root path, first/last seen); every other table carries the project id, and every query filters by it.

^^^ do we need surrealkit for migration and bootstrap of the database? or no? would be better to just recreate projects? btw project should be recreated during init, even it it present, so all data will be regenerated on request, like stats, indexes for functions etc. We need to define schema for what we need but before we need to figure what kind of data we'll store there. I think we need some kind of basic setup for now, this is discussable.

- [ ] Open the store at startup, hold one owner lock (a second server process gets a clear error), and set explicit 64 MiB block cache / 16 MiB memtable budgets. The server writes nothing inside project directories.

^^^ what this parameters means? We need to decide to be expandable but i don't think whole data will be more than few hundreds megabytes.

- [ ] Version the schema; refuse to open a newer schema; back up before migration. `server_status` reports store path, schema version, size, project count, and errors, and stays responsive when the store can't open (storage then reports degraded).

^^^ right, will need to sync with specdev-mcp version.

- [ ] Test persistence across restart, two projects isolated (same relative paths, no cross-project rows), two worktrees as separate projects, lock contention, migration failure and recovery, deleting one project's rows, and measure RSS and disk with several projects indexed.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test -p specdev-mcp --all-features`
- [ ] `cargo clippy -p specdev-mcp --all-targets --all-features -- -D warnings`
- [ ] `cargo build -p specdev --release --no-default-features`
- [ ] `specdev check`

## Manual checks

- [ ] Operator verifies that two projects show up as separate records in the one store, `git status` stays clean in both, and memory stays inside the budget.

## Context

Operator 2026-11-09 (revised the same day): one central SurrealDB for the whole MCP, same reasoning as TinyJev — the server is one interface to a complex system, not a set of per-project files; the earlier per-project `.specdev/` idea is dropped. Identity comes from 0035 (no `project_register` tools); MCP has no destructive or project-writing tools, and the store is MCP-owned cache and evidence, not a project write. SurrealDB is used now, first for 0029's code index and cached stats; a ~100 MB MCP binary and ~2 GB total with TinyJev are acceptable, so budgets aim at staying well inside that rather than at a minimal footprint. Foundation for usable MCP features: task/file graphs and indexes (0029), provenance memory and decision outcomes, operational events, and agent-supplied checkpoints (0030). These are follow-ups, not all implemented by this storage task. Only typed operations should be exposed to agents; raw unrestricted SurrealQL is not the product interface.

0022's SurrealDB 4.0.0 probe with SDK defaults disabled passed synthetic persistence/isolation/overlap assertions. Host-sized defaults peaked near 2.20 GB RSS; explicit 64 MiB block cache and 16 MiB memtable reduced the fixture to 87 MB. Those are starting probe settings, not a proven production-wide cap. Combined MCP/storage binary was 105.95 MB stripped before Candle. Record startup, actual memory, disk, and scaling separately.

SurrealDB core uses BSL terms; embedded SDK licensing does not cover engine redistribution by itself. Markdown task state remains command-owned. Database transactions do not make file changes atomic: later task mutation exposure needs common CLI/server locking and source-hash revalidation.

## Implementation handoff

- No project tools in this task beyond a read-only `project_status` (id, name, root, schema version, row counts). Trust and root resolution are 0035's; this task only stores rows for projects 0035 has resolved and trusted.
- Linked git worktrees are separate roots and get separate project ids; whether they should share rows is a later decision. Test that symlinked roots resolve to one project.
- The store is used only by the one server process holding its lock. Model memory is measured separately from store memory.
- Reset is per project (drop its rows; indexes rebuild) or whole (delete `~/.specdev/db`). Durable evidence (0030) is lost either way, so 0030 must document export before it ships. Projects never touched again keep their rows; pruning is a later decision.
- Persist durable evidence separately from rebuildable indexes. No automatic task writes or common CLI/server filesystem lock in this slice; that lock becomes a prerequisite if task mutation is later proposed. Record exact engine version, notices, and redistribution review before shipping.

## Summary

Add one bounded, central embedded SurrealDB store to MCP at `~/.specdev/db`, with rows keyed by project id.

## Log

- 2026-11-04 created: mcp project storage
- 2026-11-04 scope add crates — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add Cargo.lock — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0024-mcp-server-bootstrap
- 2026-11-09 set depends 0035-mcp-project-identity
- 2026-11-09 scope rm crates — narrowed to the MCP crate
- 2026-11-09 scope add crates/mcp — per-project SurrealKV store in .specdev/
- 2026-11-09 scope add docs/mcp.md — per-project SurrealKV store in .specdev/

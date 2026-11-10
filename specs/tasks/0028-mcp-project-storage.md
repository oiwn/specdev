---
id: 0028-mcp-project-storage
status: ready
scope: [Cargo.lock, crates/server, docs/server.md]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
grade: huge
depends: [0041-cli-service-client]
---
# Task: mcp project storage

## Plan

- [ ] Add `surrealdb = "=4.0.1"` with default features off plus `kv-mem` to `specdev-server` only; record the exact version, features, and license notes (BSL core) in Findings.
- [ ] One in-memory datastore for the whole server (`mem://`, namespace `specdev`, database `cache`), empty after every start. Each project is a `project` record keyed by 0035's project id (name, trusted root path, first/last seen), created on first resolve; every other table carries the project id, and every query filters by it.

^^^ do we need surrealkit for migration and bootstrap of the database? or no? would be better to just recreate projects? btw project should be recreated during init, even it it present, so all data will be regenerated on request, like stats, indexes for functions etc. We need to define schema for what we need but before we need to figure what kind of data we'll store there. I think we need some kind of basic setup for now, this is discussable.
&&& No surrealkit for now. It's a schema-sync and migration tool (CLI plus library, `.surql` files, v0.7); its own README says it will be deprecated if SurrealDB ships official tooling. Everything we store until 0030 is rebuildable cache, so "recreate" is the migration: on a schema-version mismatch, drop the data and rebuild on request. Bootstrap is a few `DEFINE TABLE ... IF NOT EXISTS` statements in code at startup. Revisit surrealkit when 0030 adds durable evidence that must survive upgrades.
^^^ you know, let's keep it simple for now, we'll recreate database every MCP restart, and therefore it probably can be in-memory.
&&& Basic setup for 0028, two tables only: `meta` (schema version, server version that wrote it) and `project` (id from 0035, name, root, created, last seen). Data that comes later, each task adding its own tables: 0029 code index (`file`: path, mtime, size, parse error; `item`: kind, name, signature, doc, span, metrics), 0037 spec sections and scopes, 0030 evidence memory (durable, the first data worth migrating).
&&& Recreate on init: agreed, `specdev init` should drop the project's rows and start fresh. That needs init to reach the running server, which is the ideas.md entry "`specdev init` registers the project with a running MCP". Proposal: keep 0028 to storage, and make that idea the next small task right after it (init calls the server once; the server resets that project's rows; nothing happens if the server isn't running). Until then a project row is created on first resolution.

- [ ] Open the store at startup inside a typed store module; no raw queries leave it. With no disk store there is no owner lock, data path, or block cache and memtable setting; a second server is already refused by the socket check (0040). The server writes nothing inside project directories.

^^^ what this parameters means? We need to decide to be expandable but i don't think whole data will be more than few hundreds megabytes.
&&& Both are RAM limits, not disk limits. Block cache: memory SurrealKV keeps for recently read data, so repeated reads skip the disk. Memtable: a memory buffer for recent writes, flushed to disk files when full. SurrealKV sizes both from host RAM by default (1 GiB memtable on a 16–64 GB machine); 0022 measured 2.2 GB RSS that way and 87 MB with 64 MiB / 16 MiB. The database on disk can still grow to hundreds of MB or more; with a smaller cache, reads that miss go to the SSD, which is fine for this load. Plan: keep 64/16 MiB as defaults and make them settable (`SPECDEV_MCP_DB_CACHE_MB`, `SPECDEV_MCP_DB_MEMTABLE_MB`), so growing later is a setting, not a code change.

- [ ] Bootstrap with `DEFINE TABLE IF NOT EXISTS` (`meta`, `project`, plus the `file`, `item`, and `calls` tables 0029 fills); `meta` keeps the schema and server versions for diagnostics. No migrations: a restart rebuilds. `GET /v1/status` reports engine, schema version, project/file/item counts, and errors, and stays responsive when the store fails (storage then reports degraded). `POST /v1/project/reset` drops one project's rows.

^^^ right, will need to sync with specdev-mcp version.
&&& Proposal: a separate integer schema version in code, bumped only when tables change, plus the `specdev-mcp` version that last opened the store, kept in `meta` for diagnostics. Most releases don't touch the schema, so tying the rebuild to every version bump would throw away indexes for nothing. On mismatch: drop and rebuild (no migration, per the first answer); a store written by a newer schema than the binary knows is refused with an error naming both versions. Say if you'd rather tie it to the crate version anyway.

- [ ] Test two projects isolated (same relative paths, no cross-project rows), two worktrees as separate projects, reset dropping only one project's rows, and status counters. Measure the binary size and RSS change, and record them in Findings.

^^^ i'll need to check manually if server working at least with opencode and Claude.
&&& Agreed; I'll add it to Manual checks: opencode and Claude Code each connect, `server_status` shows the project and store state, from two projects. Also noted: the handoff below still says "symlinked roots resolve to one project", which contradicts 0035 (no path rewriting); I'll drop that line when folding these answers in.
&&& 2026-11-10: MCP is removed in 0040, so the manual check is now `specdev service status` from two projects instead of opencode and Claude Code. In-memory storage is adopted per your remark above.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build --workspace`
- [ ] `cargo test --workspace`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `specdev check`

## Manual checks

- [ ] Operator runs `specdev service status` from two projects and sees them as separate records, with `git status` clean in both.

## Context

Revised 2026-11-10 (operator): in memory, used as a cache; nothing persists across restarts. The handoff below predates this; its disk points (owner lock, `~/.specdev/db`, block cache, backups) no longer apply.

Direction 2026-11-10 (operator): storage stays as planned. The server is called by the `specdev` CLI over the protocol chosen in 0039, not by agents over MCP; project identity comes from the root the CLI sends, re-checked against `~/.specdev/trusted.toml`. MCP itself is removed in 0040.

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

Add one in-memory SurrealDB cache to `specdev-server`, with rows keyed by project id.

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
- 2026-11-10 scope rm crates/mcp — crate renamed to crates/server in 0040
- 2026-11-10 scope rm docs/mcp.md — docs renamed in 0040
- 2026-11-10 scope add crates/server — in-memory SurrealDB cache in the server
- 2026-11-10 scope add docs/server.md — in-memory SurrealDB cache in the server
- 2026-11-10 set depends 0041-cli-service-client
- 2026-11-10 set grade huge
- 2026-11-10 draft approved: Approved 0039, 0040, 0041, 0028, 0029, 0033: close the protocol research on HTTP+JSON over a user-only Unix socket; replace MCP with an axum specdev-server on that socket (status, decide) and a shared specdev-api crate; add the CLI service feature (default on) with service status and decide; add the in-memory SurrealDB cache; move code stats, outline, and call graph to the server with CLI commands; make specdev stats a service call and drop syn from the CLI; scopes as listed in each task file.
- 2026-11-10 advance draft → ready
- 2026-11-10 scope approved: Cargo.lock, crates/server, docs/server.md

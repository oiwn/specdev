# Embedded store research

Candidates for replacing the remote SurrealDB with an embedded store, so a new user needs no database setup. Fjall is the baseline of `embedded-store-research` (n7dn); SurrealDB embedded with SurrealKV was measured first (yfb2, 2026-12-15).

## SurrealDB embedded (`kv-surrealkv`)

Decided (operator 2026-12-15): the embedded store becomes the server default; the remote SurrealDB is the advanced setup, installed with `--no-default-features`. RocksDB was not tried: its dependencies take too long to build. Implementation: task `embedded-store-default` (2zgr).

### Setup

- Apple M4 Pro, 12 cores, macOS; commit 04893b1; release profile `opt-level = "s"`, thin LTO, one codegen unit, stripped.
- Spike: `surrealdb` with `kv-surrealkv` added; with no `SURREALDB_HOST` the server opens `surrealkv://` at `SPECDEV_DB_PATH` (default `~/.specdev/db`), signs in nowhere, and applies `database/schema/*.surql` at startup.

### Measured

- Clean release build of `specdev-server`: 62 s today, 483 s with `kv-surrealkv` (`surrealdb-core` alone compiles for minutes).
- Binary size: 7.4 MB today, 53 MB with `kv-surrealkv`.
- Crates in the server's normal dependency tree: 309 today, 596 with `kv-surrealkv`.
- Server unit tests against the embedded engine: 186 passed, 0 failed.
- Socket tests (they start the real binary): first every request died with a stack overflow. The embedded engine's futures need more than tokio's default 2 MiB worker stack; with `thread_stack_size` at 32 MiB, 12 pass and 8 fail. The 8 expect `store_unconfigured` without `SURREALDB_HOST` and now get a working store (`connected`, 200, or 404 for an unknown project).
- One parallel run of the socket tests had 14 tests get no HTTP reply; the same tests pass alone and serially. Likely load from many servers starting at once; not confirmed.

- Two servers on one data directory (2zgr, socket test): the second exits 1 at startup with "the embedded store at <dir> is already open in another process", leaves no socket, and the first keeps working; the store opens again once the first is stopped. The lock is a non-blocking try, so nothing hangs.
- `service export` and `service import` (2zgr, socket test): a backup of one embedded server imports into another and exports again identically.
- With the 32 MiB stack: server tests pass with the embedded build (178 unit, 23 socket) and with `--no-default-features` (177 unit, 20 socket).

### Not measured

- Startup time and a `task list` round trip, embedded against the remote store (left out to avoid more release builds).
- Linux builds of `kv-surrealkv`.
- The smallest stack the release build needs (32 MiB is set for both profiles).

### What the default needs

- A default cargo feature `embedded` that adds `kv-surrealkv` and the larger worker stack; `--no-default-features` keeps today's small remote-only server.
- Schema applied at startup for the embedded store only; the remote store keeps `surrealkit sync`.
- A way for tests to force "no store" in an embedded build.
- Prebuilt binaries, because an 8-minute `cargo install` is a poor first run (task `release-binaries`, tmnq).

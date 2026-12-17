# CLI and service binaries

specdev ships two binaries: `specdev`, a light CLI that agents, the operator and the TUI call, and `specdev-server`, a local service that holds the store, computes code stats and asks the decider. This spec describes the binaries themselves: what each does, how it's built, run and released. How they talk is in `specs/protocols/client-server.md`, and what the store holds is in `specs/protocols/store.md`.

## `specdev` (the CLI)

- **What it does:** scaffolding, skill installation, checks, formatting, tracks and the TUI. It's also the client for tasks, mail, code stats, decide and the `service` commands.
- **Works without the server** for everything that reads only the repo: `check`, `fmt`, skills, tracks. Tasks, mail, stats and decide need the server.
- **Build:** one feature, `herdr` (default on), which adds `specdev ws`. That's the one place specdev launches agents. Without it, the CLI has no herdr code.
- **Light by design:** a std-only HTTP client and no async runtime. The server's heavy crates (syn, tokio, axum, surrealdb) stay out of its dependency tree.
- **Never** commits, creates branches, runs project commands (tests, builds), or generates text.
- **Install:** `cargo install --path .`, or with the server through the `just install-*` recipes below.

## `specdev-server` (the service)

- **What it does:** keeps projects, tasks, mail and events in the store; computes Rust code stats with syn (cached in memory per file); asks hosted Jev for decisions.
- **Builds:**
  - **default:** features `decide` and `embedded`, with the embedded SurrealKV store in `~/.specdev/db`. No database setup is needed, but the clean build takes several minutes and the binary is large.
  - **remote-only:** `--no-default-features`, a small binary that needs a remote SurrealDB set with `SURREALDB_*`.
- **State:**
  - the store survives restarts, and `specdev service export|import` backs projects up as JSON;
  - the code-stats cache is empty after a restart;
  - the call log (`~/.specdev/logs/calls-YYYY-MM.jsonl`) records each call without the content of request and message bodies, only their size in characters;
  - the server copies the log into the store's `event` table, which can be rebuilt from the files.
- **One per user:** a lock file next to the socket makes sure that servers started together leave exactly one.
- **Never** runs project commands, launches agents, changes git, writes inside a project, or generates text. Decide returns probabilities only.
- **Decider:** the key is `OPENROUTER_API_KEY`, from the server's `.env`. Without a key there's no decider and decide answers 503; making it optional and pluggable is task o5is.

## Lifecycle

- **Commands:** `specdev service start|stop|restart|status|health|export|import`.
  - `start` spawns `specdev-server serve` in the background (log in `~/.specdev/logs/server.log`) and waits for the socket.
  - `restart` stops a running server first, or just starts one.
  - A foreground `specdev-server serve` also works.
- **Finding the server binary:** `SPECDEV_SERVER_BIN`, else next to `specdev`, else `PATH`. Nothing starts the server on demand: when it isn't running, commands say to run `specdev service start`. No launchd, systemd or brew service yet.
- **Install and restart:** `just install-embedded` and `just install-remote` install both binaries, then run `specdev service restart`.
- **Stale binary:** a running server keeps its old code after a reinstall. It notices that its binary changed on disk, and `status` and `health` report `stale: true` so the CLI says to restart.

## Releases

- Each binary's crate is versioned on its own; the shared types live in `specdev-api`.
- CI publishes, not agents (`.github/workflows/publish.yml`), in the order `specdev-api`, `specdev-herdr`, then `specdev-server` and `specdev`.
- An agent's release prep is: bump the versions, write `CHANGELOG.md`, run `cargo publish --dry-run`, and hand over (AGENTS.md, "Releases").
- Packaging plans (prebuilt binaries for Linux x86 and macOS arm, brew, nix) are in task jzxs.

## Measurements

Release measurements record the platform, the features, repeated timings and each binary's size. They don't set universal latency or memory limits.

### Embedded store (2026-12-15)

Measured on an Apple M4 Pro (12 cores, macOS), at commit 04893b1. Release profile: `opt-level = "s"`, thin LTO, one codegen unit, stripped. Each line compares the remote-only build with the embedded build (`kv-surrealkv`).

- **Clean release build of `specdev-server`:** 62 s remote-only, 483 s embedded. `surrealdb-core` alone compiles for minutes. RocksDB was not tried, because its dependencies take too long to build.
- **Binary size:** 7.4 MB remote-only, 53 MB embedded.
- **Crates in the server's dependency tree:** 309 remote-only, 596 embedded.
- **Stack:** the embedded engine's futures overflow tokio's default 2 MiB worker stack, so the server sets 32 MiB in both profiles. The smallest stack that works was not measured.
- **Two servers on one data directory:** the second exits at startup with "the embedded store at <dir> is already open in another process" and leaves no socket. The first keeps working. The lock is a non-blocking try, so nothing hangs.
- **Schema:** the embedded store applies `database/schema/*.surql` at startup. The remote store keeps `surrealkit sync`.
- **Not measured yet:**
  - startup time and a `task list` round trip, embedded against remote;
  - Linux builds of `kv-surrealkv`.
- **Why prebuilt binaries matter:** an 8-minute `cargo install` is a poor first run. Packaging is task jzxs (tmnq covers release binaries).
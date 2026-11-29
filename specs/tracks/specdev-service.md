# Track: specdev service — server, code stats, TinyJev

## Goal

Agents call the `specdev` CLI; the CLI calls a local `specdev-server` for heavy work: Rust code stats and TinyJev decisions. Ship it as release 0.5 (CLI 0.5.0, server 0.2.0) in one run, then use it on real projects and decide from the call log what to keep, simplify, or drop.

## State

- Workspace: the root package (`specdev`, the CLI; `crates/cli` until 2026-11-24), `crates/server` (`specdev-server`), `crates/api` (`specdev-api`, shared v1 types and path rules). Contract: `specs/binaries.md`.
- Server: HTTP + JSON over a user-only Unix socket (axum); routes `GET /status`, `GET /project`, `POST /decide`, `POST /code/stats`, `POST /project/reset`, `POST /shutdown` (the `/v1` prefix was dropped 2026-11-29).
- Lifecycle: `specdev service start` spawns `specdev-server serve` detached (binary from `SPECDEV_SERVER_BIN`, next to `specdev`, or `PATH`; output to `~/.specdev/logs/server.log`); `service stop` uses the shutdown route; `specdev status` shows a `Server:` line.
- Device: Metal is a target-specific dependency feature on Apple Silicon and the default there; the `decide-metal` cargo feature is gone.
- Projects: trusted roots in `~/.specdev/trusted.toml` (via `specdev init`); the CLI sends `$PWD` in the `specdev-root` header.
- Concurrency: many CLIs can share one server and one checkout safely (locks and atomic writes; `specs/binaries.md`).
- Cache: plain in-memory maps per project (`crates/server/src/store.rs`), empty after a restart; `service status` shows project, file, and function counts.
- Code stats: the server parses Rust with syn (`crates/server/src/code.rs`) and caches raw per-function metrics by file mtime + size. Request paths are relative to the caller's directory and must stay inside the project; walks skip `target/`, dot-directories, and symlinks.
- CLI: default `service` feature with `service status`, `decide`, and `stats` (thresholds from `[stats.rust]`, hotspots shown as `name:line`). The CLI no longer depends on syn.
- Tracks: `specdev track new|list|show|checkpoint` (`crates/cli/src/track.rs`); `check`, `fmt`, `scan`, and `status` cover `specs/tracks/`; a day's checkpoints of one track share one CHANGELOG entry.
- Call log: every CLI call and server request goes to `~/.specdev/logs/calls-YYYY-MM.jsonl`.

## Decisions

- No database until a purpose is clear. The server's cache is plain in-memory maps, rebuilt after a restart. Durable data (memory, search) needs its own storage decision first.
- Syn AST work lives in the server. CLI `stats` is a service client (breaking: needs a running server; say so in the 0.5 release notes). The server returns raw metrics; the CLI applies `[stats.rust]` thresholds.
- Cache freshness: mtime + size per file, checked at request time under one lock.
- The CLI starts and stops the server (`specdev service start|stop`). No launchd or systemd unit yet; the binary never installs itself as a service.
- Metal is compiled in and the default device on Apple Silicon; CPU elsewhere. `SPECDEV_SERVER_DEVICE=cpu` overrides.
- Tracks are plain Markdown with four commands (`track new|list|show|checkpoint`) and no gates. Design: `specs/tracks.md`.
- Release 0.5 is published by the operator by hand; CLI and server version independently.
- Workflow insights go to the operator first, then `specs/ideas.md`; usefulness research may conclude "drop it".

## Units

### publish 0.5 — operator

Goal: 0.5 is on crates.io and tagged.

- [ ] Commit the working tree.
- [ ] `cargo publish -p specdev-api`, then `-p specdev-server`, then `-p specdev`; tag `v0.5.0`.
- Release notes: `specdev stats` now needs a running server (`specdev service start`); the `decide-metal` cargo feature is gone (Metal is automatic on Apple Silicon); new `specdev track` and `specdev service start|stop`.
- Website: docs refresh and the first Pages deploy are task 0047.

### after 0.5 — from logs

Goal: use specdev on real projects for a few weeks, then decide from the call log and the friction logs.

- Simplify the task pipeline (stages, approval strings, log replay) where the logs show friction.
- One TinyJev experiment where no agent judgment is available (hook or log classification); no gain means drop it and Candle.
- Code index (outline, call graph), spec search, evidence memory: only with evidence of need; storage decided then.
- Launchd/systemd unit, per-crate publish workflow, Nix (0011), Homebrew (0012).

## Acceptance

Run at every checkpoint.

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build --workspace`
- [ ] `cargo test --workspace --all-features`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `specdev check`

## Learned

- SurrealDB (`kv-mem`) cost, measured by removing it: release server binary 54.3 MB → 8.4 MB (CPU build), server release build about 43 s on a warm dependency cache, 8 MiB thread stacks no longer needed. Earlier measurements: about 30 MB idle RSS and a 6 minute cold debug build.
- Code stats on this repo (45 files, 712 functions, debug build): 246 ms cold, 10 ms from the cache.
- Installed 0.5 binaries on Apple Silicon: `specdev` 2.3 MB (2.7 MB with syn in 0.4.1), `specdev-server` 9.9 MB with Metal; model ready on Metal 586 ms after `service start`.
- Socket tests must not bind listeners in the test process (macOS close-on-exec race); make stale sockets by SIGKILLing a real server.

## Checkpoints

- 2026-11-11 — release 0.5 prepared: CLI 0.5.0 and specdev-server 0.2.0, all three crates pass `cargo publish --dry-run`, both binaries and the skills installed and checked end to end; publishing is the operator's step
- 2026-11-11 — skill and docs: the skill teaches tracks and the friction log (`specs/specdev.md`); CLI reference, code-health and decide skills, docs, README, overview, and binaries match the 0.5 commands
- 2026-11-11 — service start and stop: `specdev service start|stop`, `POST /v1/shutdown`, a `Server:` line in `specdev status`; Metal is compiled in and the default on Apple Silicon (`decide-metal` feature removed)
- 2026-11-11 — code stats on the server: `POST /v1/code/stats` parses Rust with syn and caches per file; `specdev stats` is now a service client (breaking: needs a running server) and no longer builds syn into the CLI
- 2026-11-11 — track machinery: `specdev track new|list|show|checkpoint`; `check`, `fmt`, `scan`, and `status` cover `specs/tracks/`; new `[quality.track]` limits
- 2026-11-11 — remove SurrealDB: the server cache is plain in-memory maps; release server binary 54.3 MB → 8.4 MB; status reports `cache` counts instead of `storage`
- 2026-11-11 — concurrency safety: CLI project lock on `specs/tasks/` plus atomic writes, server instance lock, CLI retries `busy` (rules in `specs/binaries.md`, Protocol).
- 2026-11-11 — 0039, 0040, 0041, 0028 accepted and closed (protocol, MCP removal, CLI client, in-memory storage).
- 2026-11-10 — track opened from tasks 0026, 0027, 0029, 0030, 0032, 0033, 0034, 0036, 0037, 0038, 0042.

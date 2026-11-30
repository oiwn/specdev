# CLI and service binaries

Agreed 2026-11-10 (operator, research 0039), cut down 2026-11-11 for release 0.5: agents call the `specdev` CLI. The CLI is the only client of `specdev-server`, a local service that does the heavy work: Rust code stats and decisions from hosted Jev (local TinyJev until 0056), with a plain in-memory cache. They talk HTTP/1.1 + JSON over a user-only Unix socket, as Docker and Tailscale do. MCP is removed (0040); SurrealDB is removed (2026-11-11) until a purpose is clear. This replaces the 2026-11-04 to 2026-11-10 MCP contract (`specdev-mcp`, rmcp, the `X-Specdev-Root` client header, "no thin client"). Evidence for that era stays in `tasks/done/0022-mcp-memory-research.md`, `0024`, and `0035`.

## Ownership and layout

- Cargo workspace: the root package (package and binary `specdev`, the CLI; 2026-11-24, before that `crates/cli`), `crates/server` (package and binary `specdev-server`), and `crates/api` (package `specdev-api`, serde only: the v1 types, socket and header constants, trust file and root resolution, path validation). CLI and server are versioned and released independently.
- **CLI:** scaffold, skill installation, inspection, checks, formatting, and structured task and track operations; useful without the server. The `service` feature (default on) adds `service start|stop|status`, `stats`, and `decide` through a std-only HTTP client. Without the feature the CLI has none of these commands. Candle, syn, tokio, and axum stay out of the CLI tree.
- **Server:** the syn code engine with per-file cached stats (refreshed by file mtime + size at request time), in plain in-memory maps, and the hosted Jev decider (OpenRouter; key from `.env` in the server's working directory, loaded at startup). No local model or weights since 0056. No project command execution, agent launching, git mutation, writes inside projects, or generative model.
- Share contracts through `specdev-api`, not process-global current directories or current-project state.

## Protocol (v1)

- **Socket:** `$SPECDEV_HOME/specdev-server.sock` (default `~/.specdev/`), directory 0700, socket 0600; `SPECDEV_SERVER_SOCKET` overrides the path. A live socket at start means "already running"; a dead one is removed; graceful shutdown removes it.
- **Project:** the CLI sends `$PWD` in the `specdev-root` header. The server picks the longest trusted root in `~/.specdev/trusted.toml` that contains it (trusted through `specdev init`). Paths in requests and responses are relative to the header's directory (the caller's working directory) and must stay inside that root; absolute paths, `..`, and symlink escapes are rejected.
- **Endpoints** (no version prefix; the CLI and server are released together): `GET /status`; `GET /project`; `POST /decide`; `POST /code/stats` (raw per-function metrics; the CLI applies thresholds); `POST /project/reset`; `POST /shutdown`; plus the task, project, mail, and export/import routes (`docs/server.md`).
- **Errors:** `{error: {code, message}}` with 400 (bad request or path), 403 (untrusted root), 422 (validation), 503 (busy with `Retry-After`, or model absent), 504 (deadline).
- **Call log (0042):** both binaries append one event envelope (`specdev_api::event`, `v` 1) per CLI call (`cli.call`), server request (`server.request`) or mail write (`mail.*`) to `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl`; message bodies and request bodies are logged as lengths, user-only files, never changes a result. The server copies new events into the store's `event` table (task-store track, unit 4). The CLI sends its session in the `specdev-session` header (`SPECDEV_SESSION`, else the project root). Off with `SPECDEV_CALL_LOG=0`; the CLI also honors `[log] calls = false`. Request content stays out of the server's tracing log.
- **Versioning:** breaking changes move to `/v2`; an unknown route tells the CLI the server is too old or too new.
- **Concurrency:** each CLI call is one connection, served concurrently. Code refresh holds one server-wide lock and parses on a blocking thread, so a changed file is parsed once. Decisions run on one worker thread with a bounded queue (default 8, 30 s deadline), which also rate-limits calls to the hosted model; overflow is retryable, expired or abandoned work is skipped, a running call finishes. The CLI retries `busy` up to 10 times, 1 s apart; other 503s are not retried.
- **Single instance:** `serve` holds an exclusive `flock` on `<socket>.lock` (default `~/.specdev/specdev-server.lock`) from before the stale-socket check until after the socket is removed, so servers started together leave exactly one. The kernel frees the lock if the server dies.
- **Several CLIs in one checkout:** commands that write task or track files (`task` subcommands except `list`, `show`, `done --dry-run`; `track new` and `track checkpoint`; `fmt` without `--check`) hold an exclusive `flock` on the `specs/tasks/` directory for their whole read-modify-write: no duplicate task numbers, no lost log entries. All CLI rewrites of specs files go through temp file + rename, so readers never see half a file. Separate worktrees are not coordinated; their task numbers can still collide at merge.

## Lifecycle

- `specdev service start` spawns `specdev-server serve` detached (own process group, output to `~/.specdev/logs/server.log`) and waits for the socket; `specdev service stop` posts `/shutdown` and waits for the socket to go away. The binary comes from `SPECDEV_SERVER_BIN`, else next to `specdev`, else `PATH`. Foreground `specdev-server serve` still works.
- No other command starts the server: a missing or refusing socket gives an error naming `specdev service start`. The binary never installs itself as a service; a launchd or `systemd --user` unit and `brew services` (0012) are possible later.
- `serve` preloads weights by default (since 2026-11-09); `SPECDEV_SERVER_PRELOAD=0` loads them on the first decide. `specdev-server prepare` downloads them explicitly; nothing downloads on a request. Measured on Metal: 911 ms load, 68.8 ms warm inference.
- Metal is a target-specific dependency feature on Apple Silicon and the default device there; other targets default to the CPU. `SPECDEV_SERVER_DEVICE` overrides.
- The cache is in memory and empty after every restart. Model weights stay in the Hugging Face cache. `~/.specdev/` holds the trust file, the socket, the call log, and the server log.

## Releases

Release 0.5 is published by the operator by hand (`cargo publish` for api, server, CLI); a per-crate publish workflow can follow. CLI releases record target, features, executable bytes, and dependency changes against the small-build baseline. Server releases record executable and model sizes, first-load and warm latency, and memory. Packaging (0011 Nix, 0012 Homebrew) keeps the CLI install light and the server opt-in.

## Task sequence

- Done: 0023 slim CLI and workspace, 0024 server bootstrap with persistent inference, 0035 project identity.
- Service chain (approved 2026-11-10): 0039 protocol research → 0040 server on the socket, MCP removed → 0041 CLI client → 0028 in-memory SurrealDB (removed again 2026-11-11).
- Everything after that runs on the tracks `specs/tracks/release.md` (what ships) and `specs/tracks/workflow.md` (store and pipeline). Ranking and complexity hints from Jev are an idea (`specs/ideas.md`, "Jev ranks the open tasks").

## Defaults for later work

Nothing here is planned until real use shows a need (see the track's "after 0.5" unit).

- **Retrieval (code index, spec index):** exact, structural, and full-text first; no embedding dependency at first. Results carry the relative path, span, and freshness. Scope overlap returns concrete witnesses and unresolved patterns, never a "safe in parallel" claim.
- **Memory:** worktree-local evidence by default; the caller supplies claims and evidence, the server validates, stores, and retrieves. Correction supersedes; forgetting removes the payload. Checkpoint load never executes instructions or edits specs. Needs a durable storage decision first.
- **Measurements** record platform, features, repeated timings, and separate executable and model resources; they don't establish universal latency or RSS limits.

## Learning from actual workflows

Show candidate insights and their evidence to the operator first. Record agreed observations in `ideas.md`, with the workflow, observed result, limitation, and possible follow-up. Distinguish a measured fact from a hypothesis; do not promote an experiment into a rule, feature, or task without operator agreement. This policy is also in root AGENTS.md; runtime logs and memory do not authorize changes to specs.

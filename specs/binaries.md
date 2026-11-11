# CLI and service binaries

Agreed 2026-11-10 (operator, research 0039): agents call the `specdev` CLI. The CLI is the only client of `specdev-server`, a local service that does the heavy work: TinyJev inference, code stats, AST outline, a name-based call graph, and an in-memory SurrealDB cache. They talk HTTP/1.1 + JSON over a user-only Unix socket, as Docker and Tailscale do. MCP is removed (0040). This replaces the 2026-11-04 to 2026-11-10 MCP contract (`specdev-mcp`, rmcp, the `X-Specdev-Root` client header, "no thin client"). Evidence for that era stays in `tasks/done/0022-mcp-memory-research.md`, `0024`, and `0035`.

## Ownership and layout

- Cargo workspace: `crates/cli` (package and binary `specdev`), `crates/server` (package and binary `specdev-server`), and `crates/api` (package `specdev-api`, serde only: the v1 types, socket and header constants, trust file and root resolution, path validation). CLI and server are versioned and released independently.
- **CLI:** scaffold, skill installation, inspection, checks, formatting, and structured task operations; useful without the server. The `service` feature (default on) adds `service status`, `decide`, `stats`, `code outline`, and `code graph` through a std-only HTTP client. Without the feature the CLI has none of these commands. Candle, syn, SurrealDB, tokio, and axum stay out of the CLI tree.
- **Server:** persistent TinyJev/Candle, the syn code engine with cached stats, outline, and call edges (refreshed by file mtime + size at request time), and the in-memory SurrealDB. Size budget accepted 2026-11-09: about 100 MB binary, about 2 GB total with TinyJev. No project command execution, agent launching, git mutation, writes inside projects, or generative model.
- Share contracts through `specdev-api`, not process-global current directories or current-project state.

## Protocol (v1)

- **Socket:** `$SPECDEV_HOME/specdev-server.sock` (default `~/.specdev/`), directory 0700, socket 0600; `SPECDEV_SERVER_SOCKET` overrides the path. A live socket at start means "already running"; a dead one is removed; graceful shutdown removes it.
- **Project:** the CLI sends `$PWD` in the `specdev-root` header. The server picks the longest trusted root in `~/.specdev/trusted.toml` that contains it (trusted through `specdev init`). Paths in requests and responses are relative to that root; absolute paths, `..`, and symlink escapes are rejected.
- **Endpoints:** `GET /v1/status`; `POST /v1/decide`; `POST /v1/code/stats`, `/v1/code/outline`, `/v1/code/graph` (name-based, `approximate: true`); `POST /v1/project/reset`.
- **Errors:** `{error: {code, message}}` with 400 (bad request or path), 403 (untrusted root), 422 (validation), 503 (busy with `Retry-After`, or model absent), 504 (deadline).
- **Call log (0042):** both binaries append one JSON line per CLI call (`source: cli`) or server request (`source: server`) to `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` through `specdev_api::calllog`; full arguments and request bodies, user-only files, never changes a result. The CLI sends its session in the `specdev-session` header (`SPECDEV_SESSION`, else the project root). Off with `SPECDEV_CALL_LOG=0`; the CLI also honors `[log] calls = false`. Request content stays out of the server's tracing log.
- **Versioning:** breaking changes move to `/v2`; an unknown route tells the CLI the server is too old or too new.
- **Concurrency:** each CLI call is one connection, served concurrently. Code refresh is single-flight per project, parsed on blocking threads. TinyJev runs on one worker thread with a bounded queue (default 8, 30 s deadline); overflow is retryable, expired or abandoned work is skipped, running kernels finish. The CLI retries `busy` up to 10 times, 1 s apart; other 503s are not retried.
- **Single instance:** `serve` holds an exclusive `flock` on `<socket>.lock` (default `~/.specdev/specdev-server.lock`) from before the stale-socket check until after the socket is removed, so servers started together leave exactly one. The kernel frees the lock if the server dies.
- **Several CLIs in one checkout:** commands that write task files (`task` subcommands except `list`, `show`, `done --dry-run`; `fmt` without `--check`) hold an exclusive `flock` on the `specs/tasks/` directory for their whole read-modify-write: no duplicate task numbers, no lost log entries. All CLI rewrites of specs files go through temp file + rename, so readers never see half a file. Separate worktrees are not coordinated; their task numbers can still collide at merge.

## Lifecycle

- The operator starts the server: `specdev-server serve` now, a launchd or `systemd --user` unit from the track's install script later, or `brew services` via the 0012 formula. The binary never installs itself as a service. `cargo install` can't register one.
- The CLI never starts the server. A missing or refusing socket gives an error with the start command.
- `serve` preloads weights by default (since 2026-11-09); `SPECDEV_SERVER_PRELOAD=0` loads them on the first decide. `specdev-server prepare` downloads them explicitly; nothing downloads on a request. Measured on Metal: 911 ms load, 68.8 ms warm inference.
- Storage is in memory and empty after every restart (0028). Model weights stay in the Hugging Face cache. `~/.specdev/` holds the trust file, the socket, and later the service logs.

## Releases

The track's publish workflow unit delivers per-crate publishing to crates.io and releases. CLI releases record target, features, executable bytes, and dependency changes against the small-build baseline. Server releases record executable and model sizes, first-load and warm latency, and memory. Packaging (0011 Nix, 0012 Homebrew) keeps the CLI install light and the server opt-in.

## Task sequence

- Done: 0023 slim CLI and workspace, 0024 server bootstrap with persistent inference, 0035 project identity.
- Service chain (approved 2026-11-10): 0039 protocol research → 0040 server on the socket, MCP removed → 0041 CLI client → 0028 in-memory SurrealDB.
- Everything after that (code stats, CLI `stats`, outline and graph, background service, release 0.5, then usefulness research, spec index, memory) is one continuous task: `specs/tracks/specdev-service.md`. Drafts 0015 ranking and 0016 complexity wait for its research.

## Defaults still in force

- **Retrieval (code index, spec index):** exact, structural, and full-text first; no embedding dependency at first. Results carry the relative path, span, and freshness. Scope overlap returns concrete witnesses and unresolved patterns, never a "safe in parallel" claim.
- **Memory (track unit "evidence memory"):** worktree-local evidence by default; the caller supplies claims and evidence, the server validates, stores, and retrieves. Correction supersedes; forgetting removes the payload. Checkpoint load never executes instructions or edits specs. Needs durable storage, which the in-memory cache doesn't give; decide that in 0030.
- **Measurements** record platform, features, repeated timings, and separate executable and model resources; they don't establish universal latency or RSS limits.

## Learning from actual workflows

Show candidate insights and their evidence to the operator first. Record agreed observations in `ideas.md`, with the workflow, observed result, limitation, and possible follow-up. Distinguish a measured fact from a hypothesis; do not promote an experiment into a rule, feature, or task without operator agreement. This policy is also in root AGENTS.md; runtime logs and memory do not authorize changes to specs.

---
id: 0041-cli-service-client
status: done
scope: [crates/cli, justfile, skills/decide/SKILL.md, skills/SKILL.md, docs/commands.md, Cargo.lock, crates/server, docs/server.md]
created: 2026-11-10
source: User 2026-11-10: specdev CLI with a default feature proxies calls to the local service API over the Unix socket
grade: huge
depends: [0040-remove-mcp]
---
# Task: cli service client

## Plan

- [x] Add the `service` cargo feature to the CLI, on by default, with a dependency on `specdev-api`. A build with `--no-default-features` has no service commands.
- [x] `crates/cli/src/client.rs`: HTTP/1.1 over std `UnixStream` (`Connection: close`, `Content-Length`), 2 s connect timeout, read timeout above the server deadline. Sends `$PWD` (from `trust::project_root()`) in the `specdev-root` header. Clear errors: not running (with `start it with specdev-server serve`), busy (retry), and the server's `{error}` message otherwise.
- [x] Commands `specdev service status` and `specdev decide` (request JSON on stdin; text, json, and toon output like the old one-shot). Converts cwd-relative path arguments to root-relative ones where a command takes paths.
- [x] Remove the server's one-shot `decide` subcommand; `justfile` `jev-*` recipes call `specdev decide`.
- [x] Update the trust prompt wording (`init.rs`, `trust.rs`) to name `specdev-server`; update `skills/decide/SKILL.md`, `skills/SKILL.md`, the `skill.rs` test, and `docs/commands.md`.
- [x] Tests in `crates/cli/tests/cli.rs` with a fake std `UnixListener` server thread: request line, header, and body; status and decide rendering; busy and not-running errors.

## Acceptance

- [x] `cargo fmt --all -- --check`
- [x] `cargo build --workspace`
- [x] `cargo build -p specdev --no-default-features`
- [x] `cargo test --workspace`
- [x] `cargo clippy --workspace --all-targets -- -D warnings`
- [x] `specdev check`

## Manual checks

- [x] A real round trip: `specdev-server serve` running, then `specdev service status` and `specdev decide` from this repo. — agent: Metal debug build on a temp `SPECDEV_HOME`; from `crates/cli`, status resolved project `specdev` (`/Users/alexch/code/specdev`), decide answered in text (`ready: yes (0.72, conf 0.44)`) and toon; after SIGTERM, status printed the not-running hint and exited 1.

## Context

Operator 2026-11-10: the `specdev` CLI is the only client of `specdev-server` (0040). The client stays std-only so the CLI keeps no async runtime. The CLI never starts the server; it errors with a hint. Several CLI processes may call at once: each call is one connection, the server handles them concurrently, and TinyJev requests queue on its single worker (503 when the queue is full). Stats moves to the service in 0029 and 0033.

## Findings

- Layout: `crates/cli/src/service.rs` (commands and reports) with `service/client.rs` (HTTP client, response parsing including chunked bodies). No new dependency; `Error::Service` carries server and connection errors.
- Deviations: std `UnixStream` has no connect timeout, and a local connect returns at once (refused or accepted), so only read and write timeouts are set (90 s, above the 30 s deadline plus a model load). No command takes paths yet, so cwd-to-root path conversion lands with `code` and `stats` in 0029 and 0033.
- `decide` defaults to text like every other command; the old one-shot defaulted to JSON. The justfile's `jev-issue` uses `--format toon`.
- The server lost its one-shot `decide`, `output.rs`, and the `toon-format` dependency; rendering lives in the CLI only.
- E2E tests point `SPECDEV_SERVER_SOCKET` at a missing path by default (`isolated()`), so no test can reach a real server.

## Review

The diff matches the plan apart from the two deviations above. The client never starts processes and maps every failure to one clear line: not running (with the start command), timeout, server error body with its code, or an unreadable response. Malformed stdin is rejected before connecting. Tests: 3 new unit tests (rendering, request parsing, response parsing) and 3 new e2e tests against a fake socket server (status with the root header, decide request body, not-running and busy errors); the old "decide is removed" assertions were replaced. Both CLI builds and clippy are clean.

## Summary

The CLI's default `service` feature talks to `specdev-server` over its Unix socket: `service status` and `decide`.

## Log

- 2026-11-10 created: cli service client
- 2026-11-10 set source User 2026-11-10: specdev CLI with a default feature proxies calls to the local service API over the Unix socket
- 2026-11-10 set depends 0040-remove-mcp
- 2026-11-10 scope add crates/cli — client, commands, justfile and skill migration
- 2026-11-10 scope add crates/server/src/server.rs — client, commands, justfile and skill migration
- 2026-11-10 scope add justfile — client, commands, justfile and skill migration
- 2026-11-10 scope add skills/decide/SKILL.md — client, commands, justfile and skill migration
- 2026-11-10 scope add skills/SKILL.md — client, commands, justfile and skill migration
- 2026-11-10 scope add docs/commands.md — client, commands, justfile and skill migration
- 2026-11-10 scope add Cargo.lock — client, commands, justfile and skill migration
- 2026-11-10 set grade huge
- 2026-11-10 draft approved: Approved 0039, 0040, 0041, 0028, 0029, 0033: close the protocol research on HTTP+JSON over a user-only Unix socket; replace MCP with an axum specdev-server on that socket (status, decide) and a shared specdev-api crate; add the CLI service feature (default on) with service status and decide; add the in-memory SurrealDB cache; move code stats, outline, and call graph to the server with CLI commands; make specdev stats a service call and drop syn from the CLI; scopes as listed in each task file.
- 2026-11-10 advance draft → ready
- 2026-11-10 scope approved: crates/cli, crates/server/src/server.rs, justfile, skills/decide/SKILL.md, skills/SKILL.md, docs/commands.md, Cargo.lock
- 2026-11-10 advance ready → in-progress/implement
- 2026-11-10 scope add crates/server — removing the one-shot decide also touches decide.rs, output.rs, the server manifest, and its docs
- 2026-11-10 scope add docs/server.md — removing the one-shot decide also touches decide.rs, output.rs, the server manifest, and its docs
- 2026-11-10 scope rm crates/server/src/server.rs — covered by crates/server
- 2026-11-10 advance in-progress/implement → in-progress/verify
- 2026-11-10 advance in-progress/verify → in-progress/review
- 2026-11-10 advance in-progress/review → approval
- 2026-11-11 approved: Accepted 0039, 0040, 0041, 0028: HTTP + JSON over a user-only Unix socket chosen and specs/binaries.md rewritten; MCP replaced by specdev-server with the specdev-api crate; CLI service feature with service status and decide; in-memory SurrealDB cache with project rows and /v1/project/reset.
- 2026-11-11 advance approval → done

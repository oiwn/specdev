---
id: 0041-cli-service-client
status: ready
scope: [crates/cli, crates/server/src/server.rs, justfile, skills/decide/SKILL.md, skills/SKILL.md, docs/commands.md, Cargo.lock]
created: 2026-11-10
source: User 2026-11-10: specdev CLI with a default feature proxies calls to the local service API over the Unix socket
grade: huge
depends: [0040-remove-mcp]
---
# Task: cli service client

## Plan

- [ ] Add the `service` cargo feature to the CLI, on by default, with a dependency on `specdev-api`. A build with `--no-default-features` has no service commands.
- [ ] `crates/cli/src/client.rs`: HTTP/1.1 over std `UnixStream` (`Connection: close`, `Content-Length`), 2 s connect timeout, read timeout above the server deadline. Sends `$PWD` (from `trust::project_root()`) in the `specdev-root` header. Clear errors: not running (with `start it with specdev-server serve`), busy (retry), and the server's `{error}` message otherwise.
- [ ] Commands `specdev service status` and `specdev decide` (request JSON on stdin; text, json, and toon output like the old one-shot). Converts cwd-relative path arguments to root-relative ones where a command takes paths.
- [ ] Remove the server's one-shot `decide` subcommand; `justfile` `jev-*` recipes call `specdev decide`.
- [ ] Update the trust prompt wording (`init.rs`, `trust.rs`) to name `specdev-server`; update `skills/decide/SKILL.md`, `skills/SKILL.md`, the `skill.rs` test, and `docs/commands.md`.
- [ ] Tests in `crates/cli/tests/cli.rs` with a fake std `UnixListener` server thread: request line, header, and body; status and decide rendering; busy and not-running errors.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build --workspace`
- [ ] `cargo build -p specdev --no-default-features`
- [ ] `cargo test --workspace`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `specdev check`

## Manual checks

- [ ] A real round trip: `specdev-server serve` running, then `specdev service status` and `specdev decide` from this repo.

## Context

Operator 2026-11-10: the `specdev` CLI is the only client of `specdev-server` (0040). The client stays std-only so the CLI keeps no async runtime. The CLI never starts the server; it errors with a hint. Several CLI processes may call at once: each call is one connection, the server handles them concurrently, and TinyJev requests queue on its single worker (503 when the queue is full). Stats moves to the service in 0029 and 0033.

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

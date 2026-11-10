---
id: 0040-remove-mcp
status: ready
scope: [Cargo.toml, Cargo.lock, crates/mcp, crates/cli/src/trust.rs, docs/mcp.md, README.md, crates/server, crates/api, docs/server.md, crates/cli/Cargo.toml]
created: 2026-11-10
source: User 2026-11-10: get rid of MCP; CLI talks to the service over the protocol chosen in 0039; rename the binary
grade: huge
depends: [0039-service-protocol-research]
---
# Task: remove mcp

## Plan

- [ ] New `crates/api` (package `specdev-api`, serde only): v1 request/response types, the `specdev-root` header and socket constants, the socket-path helper (`$SPECDEV_HOME/specdev-server.sock`, `SPECDEV_SERVER_SOCKET` override), the trust file and root resolution moved from `crates/mcp/src/project.rs`, and a root-relative path validator (no absolute paths, no `..`).
- [ ] `git mv crates/mcp crates/server`; package and binary `specdev-server`. Remove `rmcp`, `schemars`, the `/mcp` endpoint, protocol negotiation, and the TCP port. Env `SPECDEV_MCP_*` becomes `SPECDEV_SERVER_*`.
- [ ] Serve axum on a `tokio::net::UnixListener`: socket directory 0700, socket 0600; on start, a live socket means "already running", a dead one is removed; graceful shutdown removes the socket and keeps today's worker drop order.
- [ ] Routes `GET /v1/status` and `POST /v1/decide` behind a project extractor (header → trusted root). Errors are `{error: {code, message}}` with 400, 403, 422, 503 (busy, with `Retry-After`; model absent), and 504 (deadline). Keep the one-shot `decide` subcommand until 0041 moves the justfile.
- [ ] Rewrite `tests/http.rs` as model-free socket tests with raw HTTP over std `UnixStream`: status, invalid decide 422, model absent 503, untrusted 403, two concurrent clients, stale socket cleanup, second server refused, SIGTERM removes the socket.
- [ ] Docs: `docs/mcp.md` becomes `docs/server.md` (start, socket, env, curl examples); README install and setup; `specs/overview.md` architecture and dependencies.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build --workspace`
- [ ] `cargo test --workspace`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `specdev check`

## Context

Operator 2026-11-10: get rid of MCP. Agents call the `specdev` CLI; the CLI calls the local service over HTTP + JSON on a Unix socket, served by axum (decided in 0039). MCP worked with opencode and Claude Code (checked 2026-11-10), but its protocol versions, client quirks, and per-client config cost more than they give a tool whose callers always have a shell. After this task those clients lose the specdev MCP tools; their config entries should be removed. The trust check stays (operator 2026-11-10). The CLI side, skills, and justfile are 0041; this task leaves the CLI unchanged except where the shared trust types move.

## Summary

Replace MCP with HTTP + JSON over a user-only Unix socket and rename the service to `specdev-server`.

## Log

- 2026-11-10 created: remove mcp
- 2026-11-10 set source User 2026-11-10: get rid of MCP; CLI talks to the service over the protocol chosen in 0039; rename the binary
- 2026-11-10 set depends 0039-service-protocol-research
- 2026-11-10 scope add Cargo.toml — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add Cargo.lock — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add crates/mcp — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add crates/cli/src/init.rs — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add crates/cli/src/trust.rs — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add crates/cli/src/main.rs — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add crates/cli/src/skill.rs — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add docs/mcp.md — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add docs/commands.md — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add README.md — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add justfile — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add skills/SKILL.md — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add skills/decide/SKILL.md — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add website/templates/index.html — files that reference specdev-mcp or rmcp
- 2026-11-10 scope add website/scripts/content.sh — files that reference specdev-mcp or rmcp
- 2026-11-10 scope rm crates/cli/src/init.rs — CLI side moved to 0041
- 2026-11-10 scope rm crates/cli/src/main.rs — moved to 0041
- 2026-11-10 scope rm crates/cli/src/skill.rs — moved to 0041
- 2026-11-10 scope rm docs/commands.md — moved to 0041
- 2026-11-10 scope rm justfile — moved to 0041
- 2026-11-10 scope rm skills/SKILL.md — moved to 0041
- 2026-11-10 scope rm skills/decide/SKILL.md — moved to 0041
- 2026-11-10 scope rm website/templates/index.html — moved to 0041
- 2026-11-10 scope rm website/scripts/content.sh — moved to 0041
- 2026-11-10 scope add crates/server — new crate layout and docs; CLI trust.rs uses the shared trust types
- 2026-11-10 scope add crates/api — new crate layout and docs; CLI trust.rs uses the shared trust types
- 2026-11-10 scope add docs/server.md — new crate layout and docs; CLI trust.rs uses the shared trust types
- 2026-11-10 scope add crates/cli/Cargo.toml — new crate layout and docs; CLI trust.rs uses the shared trust types
- 2026-11-10 set grade huge
- 2026-11-10 draft approved: Approved 0039, 0040, 0041, 0028, 0029, 0033: close the protocol research on HTTP+JSON over a user-only Unix socket; replace MCP with an axum specdev-server on that socket (status, decide) and a shared specdev-api crate; add the CLI service feature (default on) with service status and decide; add the in-memory SurrealDB cache; move code stats, outline, and call graph to the server with CLI commands; make specdev stats a service call and drop syn from the CLI; scopes as listed in each task file.
- 2026-11-10 advance draft → ready
- 2026-11-10 scope approved: Cargo.toml, Cargo.lock, crates/mcp, crates/cli/src/trust.rs, docs/mcp.md, README.md, crates/server, crates/api, docs/server.md, crates/cli/Cargo.toml

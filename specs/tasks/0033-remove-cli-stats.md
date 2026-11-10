---
id: 0033-remove-cli-stats
status: ready
scope: [crates/cli, Cargo.lock, skills/code-health/SKILL.md, justfile, docs/commands.md, docs/configuration.md]
created: 2026-11-09
source: User 2026-11-09: move syn AST tree building into the MCP; remove specdev stats from the CLI
depends: [0029-mcp-code-spec-indexes, 0041-cli-service-client]
---
# Task: remove cli stats

## Plan

- [ ] Remove the local engine (`crates/cli/src/stats.rs`) and the syn and proc-macro2 dependencies from the CLI. `list --stats` (spec file breakdown) stays.
- [ ] `specdev stats [paths]` moves behind the `service` feature and calls `POST /v1/code/stats` (0029) through 0041's client, converting path arguments to root-relative ones; text, json, and toon output keep today's report shape.
- [ ] Keep `[stats.rust]` valid in `specdev.toml` (now read by `specdev-server`); the CLI accepts it without error and no longer uses it.
- [ ] Migrate callers: `skills/code-health/SKILL.md` (and its `skill.rs` test), the `jev-hotspot` recipe in `justfile` (stale path `src/task/transition.rs`; it picks the first function instead of sorting by complexity), `docs/commands.md`, `docs/configuration.md`, and `specs/overview.md`.
- [ ] Update CLI tests (fake server, as in 0041); record the CLI binary size before and after.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build -p specdev --release --locked`
- [ ] `cargo test --workspace`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `specdev check`

## Context

Operator 2026-11-10 (revises 2026-11-09): syn AST work moves to `specdev-server`, and `specdev stats` stays as a client command, available only when the CLI is built with the default `service` feature. Without the server running, `stats` errors with the start hint. This is a breaking CLI change; note it in the release notes of the version that ships it (see 0032). Lands after 0029 provides the endpoint and 0041 the client.

## Summary

`specdev stats` calls the server's cached code stats; the CLI drops its local syn engine.

## Log

- 2026-11-09 created: remove cli stats
- 2026-11-09 set source User 2026-11-09: move syn AST tree building into the MCP; remove specdev stats from the CLI
- 2026-11-09 set depends 0029-mcp-code-spec-indexes
- 2026-11-09 scope add crates/cli — drop the stats command and syn deps from the CLI; migrate the skill, recipes, and docs to the MCP tool
- 2026-11-09 scope add Cargo.lock — drop the stats command and syn deps from the CLI; migrate the skill, recipes, and docs to the MCP tool
- 2026-11-09 scope add skills/code-health/SKILL.md — drop the stats command and syn deps from the CLI; migrate the skill, recipes, and docs to the MCP tool
- 2026-11-09 scope add justfile — drop the stats command and syn deps from the CLI; migrate the skill, recipes, and docs to the MCP tool
- 2026-11-09 scope add docs/commands.md — drop the stats command and syn deps from the CLI; migrate the skill, recipes, and docs to the MCP tool
- 2026-11-09 scope add docs/configuration.md — drop the stats command and syn deps from the CLI; migrate the skill, recipes, and docs to the MCP tool
- 2026-11-10 set depends 0029-mcp-code-spec-indexes, 0041-cli-service-client
- 2026-11-10 scope add crates/cli/src/skill.rs — code-health skill test
- 2026-11-10 scope rm crates/cli/src/skill.rs — already covered by crates/cli
- 2026-11-10 draft approved: Approved 0039, 0040, 0041, 0028, 0029, 0033: close the protocol research on HTTP+JSON over a user-only Unix socket; replace MCP with an axum specdev-server on that socket (status, decide) and a shared specdev-api crate; add the CLI service feature (default on) with service status and decide; add the in-memory SurrealDB cache; move code stats, outline, and call graph to the server with CLI commands; make specdev stats a service call and drop syn from the CLI; scopes as listed in each task file.
- 2026-11-10 advance draft → ready
- 2026-11-10 scope approved: crates/cli, Cargo.lock, skills/code-health/SKILL.md, justfile, docs/commands.md, docs/configuration.md

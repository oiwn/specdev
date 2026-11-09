---
id: 0033-remove-cli-stats
status: draft
scope: [crates/cli, Cargo.lock, skills/code-health/SKILL.md, justfile, docs/commands.md, docs/configuration.md]
created: 2026-11-09
source: User 2026-11-09: move syn AST tree building into the MCP; remove specdev stats from the CLI
depends: [0029-mcp-code-spec-indexes]
---
# Task: remove cli stats

## Plan

- [ ] Remove the `stats` command: `crates/cli/src/stats.rs`, `mod stats` and `Commands::Stats` in `main.rs`, and the syn and proc-macro2 dependencies. `list --stats` (spec file breakdown) stays.
- [ ] Keep `[stats.rust]` valid in `specdev.toml` (now read by `specdev-mcp`); the CLI accepts it without error and no longer uses it.
- [ ] Migrate callers to the MCP `code_stats`/`code_hotspots` tools: `skills/code-health/SKILL.md` (and its `skill.rs` test), the `jev-hotspot` recipe in `justfile` (it also uses the stale path `src/task/transition.rs` and picks the first function, not the worst), `docs/commands.md`, `docs/configuration.md`, and `specs/overview.md`.
- [ ] Update CLI tests; record the CLI binary size before and after.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build -p specdev --release --locked`
- [ ] `cargo test --workspace`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `specdev check`

## Context

Operator decision 2026-11-09: syn AST work moves to MCP, with no thin client in the CLI (same rule as `decide`). This is a breaking CLI change; note it in the release notes of the version that ships it (see 0032). Lands after 0029 provides the replacement tools.

## Summary

Remove `specdev stats` and its syn dependencies from the CLI; the MCP code index replaces it.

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

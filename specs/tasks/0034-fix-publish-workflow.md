---
id: 0034-fix-publish-workflow
status: draft
scope: [.github/workflows/publish.yml, crates/cli, crates/mcp/Cargo.toml, skills, references, README.md]
created: 2026-11-09
source: User 2026-11-09: fix the publish workflow after the CLI/MCP split; install both binaries from crates.io
depends: [0036-mcp-background-service, 0038-skill-specdev-feedback]
---
# Task: fix publish workflow

## Plan

- [ ] Make the CLI crate packageable: `crates/cli/src/skill.rs` embeds `skills/` and `references/` from the repo root, which `cargo package` leaves out. First try symlinks inside `crates/cli` (no link churn); if the packaged crate doesn't build, move both folders into `crates/cli/` and add the files whose links change (`AGENTS.md`, `docs/`, website templates) to scope.
- [ ] Add `repository`, `readme`, `keywords`, and `categories` to `crates/mcp/Cargo.toml`.
- [ ] Rewrite `publish.yml` per crate: trigger on `crates/*/Cargo.toml` changes on `main` (plus manual dispatch); read each crate's version from its own manifest; check crates.io per crate; `cargo publish -p <crate>` only for new versions.
- [ ] Test before publishing with `--workspace` on Linux and macOS (model-free tests, CPU build).
- [ ] Tag and release per crate: `vX.Y.Z` for the CLI (continues existing tags), `specdev-mcp-vX.Y.Z` for the server. Re-runs stay safe: every step skips work already done.
- [ ] README: end-user install from crates.io — `cargo install specdev`, `cargo install specdev-mcp` (`--features decide-metal` on macOS), `specdev-mcp prepare`, `serve`, and the client JSON with protocol `2026-07-28`.

## Acceptance

- [ ] `cargo publish -p specdev --dry-run --allow-dirty`
- [ ] `cargo publish -p specdev-mcp --dry-run --allow-dirty`
- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test --workspace`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `specdev check`

## Context

Found 2026-11-09: the workflow predates the CLI/MCP split. It watches the root `Cargo.toml`, which no longer has a `version` line, so it never triggers and would read an empty version; it publishes and tests only the default member (CLI); one `vX.Y.Z` tag can't serve two independently versioned crates. `cargo publish -p specdev --dry-run` fails on the five `include_str!` paths outside the crate. `specdev-mcp` packages fine (only a missing-repository warning). Only `specdev` 0.4.0 is on crates.io today. Publishing stays the operator's action: the workflow runs when the user merges a version bump. Runs last in the release 0.5 chain, after 0036 and 0038 (operator 2026-11-09), so it packages the final skill and tool set; the README install step extends 0036's docs rather than replacing them. Blocks release 0032. Takes over the release half of retired draft 0025: CLI and MCP version and release independently, with no lockstep unless a contract requires it, and CI stays model-free and Rust-only.

## Summary

Make both crates publishable and release them independently from one workflow; document installing the MCP server from crates.io.

## Log

- 2026-11-09 created: fix publish workflow
- 2026-11-09 set source User 2026-11-09: fix the publish workflow after the CLI/MCP split; install both binaries from crates.io
- 2026-11-09 scope add .github/workflows/publish.yml — per-crate release workflow, packageable embedded skill files, MCP crate metadata, end-user MCP install docs
- 2026-11-09 scope add crates/cli — per-crate release workflow, packageable embedded skill files, MCP crate metadata, end-user MCP install docs
- 2026-11-09 scope add crates/mcp/Cargo.toml — per-crate release workflow, packageable embedded skill files, MCP crate metadata, end-user MCP install docs
- 2026-11-09 scope add skills — per-crate release workflow, packageable embedded skill files, MCP crate metadata, end-user MCP install docs
- 2026-11-09 scope add references — per-crate release workflow, packageable embedded skill files, MCP crate metadata, end-user MCP install docs
- 2026-11-09 scope add README.md — per-crate release workflow, packageable embedded skill files, MCP crate metadata, end-user MCP install docs
- 2026-11-09 set depends 0036-mcp-background-service, 0038-skill-specdev-feedback

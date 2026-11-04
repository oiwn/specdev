---
id: 0023-slim-cli-binary
status: draft
scope: [Cargo.toml, Cargo.lock, src/**, tests/**, crates, README.md]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
grade: huge
---
# Task: slim cli binary

Implementation is absorbed into 0024-mcp-server-bootstrap as one coordinated batch. This file remains a reference draft, not a separate implementation prerequisite. User approved the combined plan with “Implement the plan.”

## Plan

- [ ] Finalize the workspace/package boundary in `specs/binaries.md`; extract shared deterministic operations and migrate the CLI with its behavior/tests intact. Refine the provisional `crates` scope to selected paths before coding.
- [ ] Make the CLI package independently buildable/installable; its normal dependency tree must exclude MCP dependencies, and default workspace builds compile only CLI/core. The shared lockfile may still resolve other workspace members. Preserve working-directory handling, task gates, machine-readable reports, and skill installation.
^^^ it's also need to be versioning independently. If possible
&&& Yes. Each package declares its own version; CLI keeps 0.4.1 during extraction and MCP/core start at 0.1.0. Core stays unpublished initially.
- [ ] Remove `specdev decide`, inference features, Candle, tokenizers/model downloads, MCP, embedded DB, and service-runtime dependencies from CLI. Relocate inference, decision types, device/cache setup, and parity tooling into MCP; document the breaking change. Keep current stats behavior until 0027 recommends its placement.
- [ ] Apply the measured size-oriented release profile, inspect normal dependencies, record artifact bytes and basic command timings on macOS first, then Linux; target the roughly 2.5 MB reference without claiming identical sizes across platforms.
^^^ no need linux, it's my personal tool and i use osx
&&& Agreed. This batch verifies and measures macOS only; Linux verification is removed from the combined implementation plan.
- [ ] Run package-specific regression checks and update CLI installation/migration instructions; identify shared-core publishing/version requirements for independent CLI/MCP releases.
^^^ would be nice to have e2e tests suite for some kind of test project, but will need to think about it first, this deserve separate section
&&& Agreed. Preserve the existing CLI suite and add a small disposable sample-project workflow under the separate E2E section in 0024.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build -p specdev --release --no-default-features`
- [ ] `cargo test -p specdev-core -p specdev --all-features`
- [ ] `cargo clippy -p specdev-core -p specdev --all-targets --all-features -- -D warnings`
- [ ] `cargo tree -p specdev -e normal`
- [ ] `specdev check`

## Manual checks

- [ ] CLI works without an MCP installation; operator accepts the measured size and compatibility changes.

## Context

User 2026-11-04 adopted the split after 0022 measured a 2,521,184-byte CLI and a 105,953,192-byte stripped SurrealDB/MCP probe excluding TinyJev. The CLI reference still includes current AST stats. Keep useful deterministic commands independent of a service; do not move components merely to make this binary look smaller while breaking its role.

This is the requested CLI-wide migration, hence huge grade and provisional broad source scopes. Proposed package names/layout are in `specs/binaries.md`; review them before moves. Follow-up 0024 consumes the boundary, and 0025 owns the complete dual-binary developer/release workflow. This task does not approve the queued new application features in 0015/0016.

## Implementation handoff

- Proposed extraction contract: `specs/binaries.md`. Keep clap/stdin/stdout/exit codes and skill installation in CLI; give core operations explicit roots and typed results/errors. Preserve task body bytes, log replay, gates, and all existing output formats. Server must not import the CLI binary.
- Inventory `include_str!` paths for `skills/` and `references/`, packaging contents, e2e binary discovery, and `examples/parity/main.rs` before moves. Preserve a runnable parity check while transferring inference ownership; 0024 must not depend on deleted source or a broken example.
- Compare default build and CLI `--all-features` dependency trees, not only `--no-default-features`; no ML/service dependency may hide behind a CLI feature. Verify commands from a non-repository cwd using an explicit project root where supported. Record clean CLI-only install and artifact smoke results.
- Operator settled compatibility: full MCP move, no CLI thin client or inference features. Verify CLI help excludes decide, rejected legacy invocations have no network/model side effects, and core imports no inference machinery. No crates.io-install promise until core publication is resolved. Add exact moved asset/example paths to scope before implementation.

## Summary

Split the lightweight specdev CLI and deterministic core from the heavy MCP runtime, with reproducible size and dependency measurements.

## Log

- 2026-11-04 created: slim cli binary
- 2026-11-04 scope add Cargo.toml — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add Cargo.lock — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add src/** — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add tests/** — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add crates — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add README.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set grade huge

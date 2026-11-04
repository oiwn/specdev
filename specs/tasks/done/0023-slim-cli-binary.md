---
id: 0023-slim-cli-binary
status: done
scope: [Cargo.toml, Cargo.lock, src/**, tests/**, README.md, crates/cli, skills]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
grade: huge
---
# Task: slim cli binary

Implementation was delivered under 0024-mcp-server-bootstrap as one coordinated batch. User now requests closure of completed tasks: “ok let's close the tasks we done.” This record is reconciled to the delivered CLI portion; no new implementation is required.

## Plan

- [x] Move CLI into crates/cli in a two-member workspace; preserve deterministic operations and existing behavior/tests. Shared-core extraction was dropped when user clarified two crates.
- [x] Make CLI independently buildable/installable/versioned; exclude MCP dependencies from its normal/all-feature trees. Default builds select only CLI; preserve task gates, reports, working-directory behavior and skill installation.
^^^ it's also need to be versioning independently. If possible
&&& Each package declares its own version: CLI 0.4.1 and MCP 0.1.0. Final layout has no core crate.
- [x] Move all inference machinery to MCP; remove CLI decide/features and document the breaking change. Keep offline stats. Numerical validation completed; golden/Python scaffolding subsequently removed at user request.
- [x] Apply the measured size-oriented release profile, inspect dependencies and record executable bytes/basic timings on macOS only. Measurements are in 0024.
^^^ no need linux, it's my personal tool and i use osx
&&& Agreed. This batch verifies and measures macOS only; Linux verification is removed from the combined implementation plan.
- [x] Verify regressions, isolated installation, dependency boundaries and CLI migration instructions; retain independent package versions without a shared-core publication dependency.
^^^ would be nice to have e2e tests suite for some kind of test project, but will need to think about it first, this deserve separate section
&&& Agreed. Preserve the existing CLI suite and add a small disposable sample-project workflow under the separate E2E section in 0024.

## Acceptance

- [x] `cargo fmt --all -- --check`
- [x] `cargo build -p specdev --release --no-default-features`
- [x] `cargo test --workspace --all-features`
- [x] `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- [x] `cargo tree -p specdev -e normal --all-features`
- [x] `specdev check`

## Manual checks

- [x] CLI works without an MCP installation; operator accepts the measured size and compatibility changes. — agent: isolated CLI installation, service-independence tests and dependency inspection passed; user acceptance: "ok let's close the tasks we done."

## Context

User 2026-11-04 adopted the split after 0022 measured a 2,521,184-byte CLI and a 105,953,192-byte stripped SurrealDB/MCP probe excluding TinyJev. The CLI reference still includes current AST stats. Keep useful deterministic commands independent of a service; do not move components merely to make this binary look smaller while breaking its role.

This is the requested CLI-wide migration, hence huge grade and provisional broad source scopes. Proposed package names/layout are in `specs/binaries.md`; review them before moves. Follow-up 0024 consumes the boundary, and 0025 owns the complete dual-binary developer/release workflow. This task does not approve the queued new application features in 0015/0016.

## Implementation handoff

- Proposed extraction contract: `specs/binaries.md`. Keep clap/stdin/stdout/exit codes and skill installation in CLI; give core operations explicit roots and typed results/errors. Preserve task body bytes, log replay, gates, and all existing output formats. Server must not import the CLI binary.
- Inventory `include_str!` paths for `skills/` and `references/`, packaging contents, e2e binary discovery, and `examples/parity/main.rs` before moves. Preserve a runnable parity check while transferring inference ownership; 0024 must not depend on deleted source or a broken example.
- Compare default build and CLI `--all-features` dependency trees, not only `--no-default-features`; no ML/service dependency may hide behind a CLI feature. Verify commands from a non-repository cwd using an explicit project root where supported. Record clean CLI-only install and artifact smoke results.
- Operator settled compatibility: full MCP move, no CLI thin client or inference features. Verify CLI help excludes decide, rejected legacy invocations have no network/model side effects, and core imports no inference machinery. No crates.io-install promise until core publication is resolved. Add exact moved asset/example paths to scope before implementation.

## Summary

Extract the independently versioned lightweight CLI into crates/cli, retaining offline behavior and excluding inference/service dependencies; delivered in the combined 0024 batch.

## Review

Delivered under 0024; deterministic modules moved byte-for-byte, CLI regression/independence tests pass, CLI installed into an isolated temporary root, and dependency isolation was inspected. Acceptance commands were executed during combined-batch verification. User requested closure; manual evidence is recorded above.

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
- 2026-11-05 scope add crates/cli — Final delivered CLI package and its embedded skill assets
- 2026-11-05 scope add skills — Final delivered CLI package and its embedded skill assets
- 2026-11-05 scope rm crates — Final two-crate layout; CLI-specific record covers crates/cli
- 2026-11-05 draft approved: ok let's close the tasks we done.
- 2026-11-05 advance draft → ready
- 2026-11-05 scope approved: Cargo.toml, Cargo.lock, src/**, tests/**, README.md, crates/cli, skills
- 2026-11-05 advance ready → in-progress/implement
- 2026-11-05 baseline: crates/mcp/examples/parity/main.rs@deleted, crates/mcp/src/decide.rs@41776d61ebe6, crates/mcp/src/server.rs@c917467fbabc, crates/mcp/tests/fixtures/decide/golden.json@deleted, crates/mcp/tests/fixtures/decide/reference/gen_golden.py@deleted, crates/mcp/tests/fixtures/decide/reference/pyproject.toml@deleted, crates/mcp/tests/fixtures/decide/reference/uv.lock@deleted, justfile@cfe7c31e913b
- 2026-11-05 advance in-progress/implement → in-progress/verify
- 2026-11-05 advance in-progress/verify → in-progress/review
- 2026-11-05 advance in-progress/review → approval
- 2026-11-05 approved: ok let's close the tasks we done.
- 2026-11-05 advance approval → done

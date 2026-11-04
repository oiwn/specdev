---
id: 0025-dual-binary-workflow
status: draft
scope: [justfile, .github/workflows/**, packaging, README.md, flake.nix, flake.lock]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
depends: [0024-mcp-server-bootstrap]
---
# Task: dual binary workflow

## Plan

- [ ] Define documented per-package build, test, run, install, artifact-rendering, and cleanup recipes for CLI/core and MCP; root defaults should keep lightweight CLI development fast. Expose the commands through the existing task runner without making specdev execute project commands.
- [ ] Make each binary independently developable and releasable, with explicit shared-core version compatibility/publication order, separate artifacts/checksums, and separate dependency/resource measurements. Avoid lockstep CLI/MCP versions unless a contract actually requires it.
- [ ] Document MCP start/stop, client configuration, optional weights/device setup, storage location, upgrades, and recovery; CLI-only installation must not download weights or install a service. Validate a clean local setup and two-client reconnect flow.
- [ ] Reconcile Nix/Homebrew drafts 0011/0012 and release workflows with workspace package paths and opt-in MCP delivery; keep CI model-free and Rust-only. Numerical parity is already established; do not reintroduce golden fixtures or Python tooling. Finalize changed packaging scopes before editing them.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build -p specdev --release --locked`
- [ ] `cargo build -p specdev-mcp --release --locked`
- [ ] `cargo test --workspace --all-features --locked`
- [ ] `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`
- [ ] `specdev check`

## Manual checks

- [ ] Operator can build/install each binary separately and start/reconnect two independent protocol clients using the documented MCP workflow.

## Context

User explicitly requested setup/rendering and independent development workflows for both binaries. Here artifact rendering means building/package-producing distributables, not image/UI rendering. Layout and ownership are in `specs/binaries.md`; 0023/0024 deliver binaries first. Release/publish actions remain operator-owned; this task prepares and verifies the workflow.

Nix/Homebrew tasks already exist as drafts. Coordinate their package paths rather than create competing installation mechanisms; they need not ship MCP by default. Research probes used 64 MiB block-cache and 16 MiB memtable bounds to avoid server-sized defaults; setup must carry explicit product budgets when 0028 adds storage.

## Implementation handoff

- Build from a clean checkout with separate CLI/MCP package commands and artifacts. Record core revision/version in each release; initial delivery uses tagged-source builds and binary archives. Publishing core/crates.io is a separate explicit decision, not an assumed consequence of the workspace move.
- Migration inventory: `justfile` decide callers, both experimental skills, skill installer assets, hooks, release workflow, Nix/Homebrew package paths, and README. Add missing exact paths to scope before edits. Full MCP ownership is settled: remove CLI inference commands/features from setup instructions and migrate decision callers to MCP; no thin-client recipe.
- Document foreground start/shutdown first, endpoint configuration without embedding credentials in tracked files, explicit model preparation, and clean uninstall. Test CLI with MCP absent and MCP with weights absent; neither install path should silently fetch a model. Storage setup is versioned as unavailable until 0028 lands.
- Record protocol-client SDK/version, transport/protocol, setup steps, concurrency, disconnect/reconnect, service restart, and failure reporting. Initial verification uses two generic clients; optional named-app smoke checks record app/version without making app selection a gate. Support claims cover tested configurations only. Cross-platform CI can cover Linux where no local Linux machine is available.

## Summary

Provide independent build, installation, setup, and artifact/release workflows for the CLI and MCP binaries.

## Log

- 2026-11-04 created: dual binary workflow
- 2026-11-04 scope add justfile — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add .github/workflows/** — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add packaging — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add README.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add flake.nix — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add flake.lock — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0023-slim-cli-binary, 0024-mcp-server-bootstrap
- 2026-11-04 set depends 0024-mcp-server-bootstrap

---
id: 0024-mcp-server-bootstrap
status: draft
scope: [crates, Cargo.toml, Cargo.lock, tests/fixtures/decide/**, README.md]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
grade: huge
depends: [0023-slim-cli-binary]
---
# Task: mcp server bootstrap

## Plan

- [ ] Establish the independently installable `specdev-mcp` package after 0023, refine crate scopes, and use rmcp for one local Streamable HTTP service serving multiple clients; keep CLI dependencies isolated.
- [ ] Start with standard protocol discovery/version compatibility and legacy initialization/ping where applicable. Add read-only `server_status` for application readiness, capabilities, model/device state, queue depth, and component errors; it must work without weights or a database.
- [ ] Move the proven Candle/TinyJev runtime behind a bounded worker, keeping loaded weights shared across requests; expose typed `decide` requests with complete probabilities and validation. Make download/preload explicit, support CPU/Metal configuration, and retain the model-free CI path and golden parity check.
- [ ] Implement bounded requests/cancellation, graceful shutdown, structured errors/logging, local access controls, and reconnect behavior. Do not keep a mutable client-global current project; storage tools later require explicit identifiers. Add a stdio bridge only if actual client compatibility requires it.
- [ ] Verify two clients share the service, absent-model status remains responsive, protocol versions negotiate correctly, and normal calls cannot silently authorize task transitions. Measure service executable and combined model memory/load/warm latency separately.

## Acceptance

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build -p specdev-mcp --release`
- [ ] `cargo test -p specdev-mcp --all-features`
- [ ] `cargo clippy -p specdev-mcp --all-targets --all-features -- -D warnings`
- [ ] `specdev check`

## Manual checks

- [ ] Operator accepts shared inference, responsive status, and measured combined resource use demonstrated with two independent protocol clients.

## Context

This is the requested separate heavy binary, hence huge grade; it is a bootstrap plus relocation of existing inference, not approval for every proposed memory/search feature. Generic typed decision capability can ship experimentally while 0026 evaluates applications. SurrealDB/project tools are 0028; indexes and memory are 0029/0030. Setup/release is 0025.

The 0022 scratch probe proved two older-protocol HTTP clients can discover and call one database-backed tool; it did not validate the actual harness matrix or include Candle. Plan both current `server/discover` and supported older initialization flows. `ping` exists in 2025-11-25 but was removed in 2026-07-28; a custom healthcheck tool is unnecessary for transport responsiveness. `server_status` adds component readiness that protocol liveness does not supply. Sources: `specs/binaries.md`.

## Implementation handoff

- Read proposed lifecycle defaults in `specs/binaries.md`. First slice exposes `server_status` and typed `decide`, without database or task-mutation tools. Decide is project-independent until outcomes are persisted; later stored runs require explicit project/worktree IDs.
- Full inference ownership is settled: model download/cache/loading, tokenizer, CPU/Metal configuration, decision types, parity runner, and inference-facing instructions move here. No CLI transport wrapper. Migrate prior CLI callers through documented MCP tools or server-owned test tooling; preserve decision semantics, not the obsolete CLI invocation.
- Preserve choice/score validation, criteria ordering, complete probabilities, confidence definition, and model/tokenizer revisions. Reject invalid/oversized input before inference; record queue wait separately from load and forward-pass timing. Device selection belongs to server setup, not competing per-client worker reconfiguration.
- Test two simultaneous clients, busy queue, deadline expiry, queued cancellation, disconnect/retry, missing weights, load failure, and shutdown with work in flight. Status and malformed-request responses must not wait behind model execution. A timeout cannot promise running GPU work stopped.
- Pin the SDK and publish the protocol versions actually exercised. Test current discovery and supported legacy handshake independently; unsupported versions fail explicitly. Recheck SDK support rather than hand-writing guessed compatibility. Source: [rmcp transport/features](https://docs.rs/rmcp/3.8.0/rmcp/) and the protocol links in `specs/binaries.md`.
- Keep ordinary tests model-free; migrate the release parity runner to call this runtime and explicitly run it with cached weights. Two independent protocol clients must exercise actual inference through the same service/worker; record sharing, startup/load/warm timing, and combined memory. Transport-only probes do not prove shared inference. Named-app smoke checks are optional until an app is selected.

## Summary

Bootstrap the separate MCP binary with protocol/status support and shared, bounded local TinyJev inference.

## Log

- 2026-11-04 created: mcp server bootstrap
- 2026-11-04 scope add crates — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add Cargo.toml — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add Cargo.lock — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add tests/fixtures/decide/** — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add README.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0023-slim-cli-binary
- 2026-11-04 set grade huge

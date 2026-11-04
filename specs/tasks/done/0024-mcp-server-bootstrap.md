---
id: 0024-mcp-server-bootstrap
status: done
scope: [Cargo.toml, Cargo.lock, README.md, crates/cli, crates/mcp, justfile, prek.toml, .mcp.json, src, tests, examples, skills]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
grade: huge
---
# Task: mcp server bootstrap

## Combined batch

0024 owns the combined CLI/MCP split; 0023 remains a reference draft. User clarified two crates during implementation. Deterministic task operations remain in CLI because bootstrap MCP exposes no task operations; a shared core is unnecessary in this slice.

## Plan

- [x] Virtual workspace, resolver 3, crates/cli and crates/mcp; default member CLI only. Independent versions: CLI 0.4.1, MCP 0.1.0.
- [x] Keep deterministic commands, rendering, skill installation, formats, gates, task-body bytes, and offline stats in CLI. Preserve regression coverage and add a disposable sample-project check with MCP unavailable.
- [x] Remove CLI decide and inference features. Move inference, device/cache setup and recipes into MCP; no CLI transport client. One-shot recipes use specdev-mcp decide. Remove golden vectors, parity runners and Python tooling after establishing parity, per operator correction on 2026-11-05.
- [x] Apply measured CLI release profile and a separate speed-oriented MCP profile. Record executable bytes, dependency isolation, timings and memory on macOS only.
- [x] Pin rmcp 3.8.0, modern 2026-07-28 Streamable HTTP only. Foreground service binds only to 127.0.0.1, default port 3847, without tokens per operator request. SIGINT/SIGTERM shutdown joins the worker. No storage/task-mutation tools.
- [x] Expose server_status and validated decide with generated question schema. Explicit preparation, optional preload, cached-only calls, CPU/Metal startup selection, one shared worker, bounded queue and configurable deadlines. Skip closed/expired queued jobs; running GPU operations finish normally.
- [x] Preserve complete probabilities, top choice, confidence and score semantics. Bound HTTP input and tokenized batch size. Status reports package/protocol/device/model state, active/waiting work, load count, separate timings and component errors independently of inference.
- [x] Supply credential-free .mcp.json with explicit modern selection; document fish-compatible build/install/start/prepare/connect/stop. Release automation stays 0025.

## E2E testing

Preserve disposable CLI lifecycle fixtures and service-independence coverage. Model-free Rust tests cover HTTP, concurrent clients, missing cache, queue/deadline/cancellation, reconnect and shutdown. Numerical parity is already established; no retained golden dataset or Python reference environment. User verifies Pi manually; independent clients prove shared inference.

## Automatic project naming

Investigate now; implement registration with storage in 0028. Suggest repository directory basename, falling back to canonical directory basename outside Git. Git top-level/common-directory paths distinguish roots and related worktrees. Persistent IDs remain separate from display names. Document duplicate names, same-remote clones, symlinks, linked worktrees, detached HEAD and non-Git roots; never merge by name/remote. Bootstrap tools remain project-independent.

## Original draft discussion

- [ ] Establish the independently installable `specdev-mcp` package after 0023, refine crate scopes, and use rmcp for one local Streamable HTTP service serving multiple clients; keep CLI dependencies isolated.
^^^ maybe not after but at the same time
&&& Agreed. 0024 owns the combined batch; 0023 is retained only as a reference draft and removed from prerequisites.
- [ ] Start with standard protocol discovery/version compatibility and legacy initialization/ping where applicable. Add read-only `server_status` for application readiness, capabilities, model/device state, queue depth, and component errors; it must work without weights or a database.
^^^ no need legacy. wtf is queue depth?
&&& Modern protocol only. Queue depth means inference requests waiting while the shared worker is busy; the bound prevents unlimited pending work. The installed Pi adapter supports explicit modern protocol selection but otherwise defaults to legacy.
- [ ] Move the proven Candle/TinyJev runtime behind a bounded worker, keeping loaded weights shared across requests; expose typed `decide` requests with complete probabilities and validation. Make download/preload explicit, support CPU/Metal configuration, and retain the model-free CI path and golden parity check.
- [ ] Implement bounded requests/cancellation, graceful shutdown, structured errors/logging, local access controls, and reconnect behavior. Do not keep a mutable client-global current project; storage tools later require explicit identifiers. Add a stdio bridge only if actual client compatibility requires it.
^^^ i think to avoid mistakes we need to name it automatically, maybe from git, this will require investigation
&&& Agreed: investigate Git-derived display names and worktree identity now in the separate section above; persistent registration belongs to 0028. Names and remotes alone are not unique identifiers.
- [ ] Verify two clients share the service, absent-model status remains responsive, protocol versions negotiate correctly, and normal calls cannot silently authorize task transitions. Measure service executable and combined model memory/load/warm latency separately.
^^^ i'll verify manually from Pi harness, you need to make connection file for it, like this https://github.com/oiwn/exodata/blob/main/.mcp.json
&&& Include root .mcp.json with the same mcpServers HTTP shape, local endpoint, environment authorization and explicit modern protocol selection. Your Pi smoke check is required; automated clients verify shared inference separately.

## Acceptance

- [x] `cargo fmt --all -- --check`
- [x] `cargo build -p specdev-mcp --release`
- [x] `cargo build -p specdev --release --no-default-features`
- [x] `cargo test --workspace --all-features`
- [x] `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- [x] `cargo tree -p specdev -e normal --all-features`
- [x] `specdev check`

## Manual checks

- [x] Operator connects through Pi using .mcp.json, discovers both tools, and calls status and inference. — user: "specdev_decide succeeded on first call"; reported both tools, P(true)=0.902, model ready, model_loads=1, Metal load_ms=911 and inference_ms=68.8.
- [x] Operator accepts CLI compatibility changes and measured size/resource results; two independent automated clients demonstrate shared real inference. — agent: concurrent independent SDK clients completed inference with model_loads=1; user requested "ok let's close the tasks we done." and confirmed healthy Metal inference in Pi.

## Context

This huge-grade batch relocates inference and bootstraps MCP. Applications remain 0026, storage 0028, indexes/memory 0029/0030, delivery automation 0025.

SDK handles modern discovery/tools. Only 2026-07-28 is supported. Two clients exercised Pi adapter 7.0.0's installed SDK 2.3.1; actual Pi harness smoke remains pending.

## Implementation handoff

- Only server_status/decide ship here. Stored runs later require explicit project/worktree IDs; bootstrap has no database or task mutations.
- MCP owns all inference machinery. CLI has no transport wrapper. Prior callers use MCP tools or explicitly documented offline test tooling.
- Preserve choice/score validation, criteria ordering, complete probabilities, confidence definition, and model/tokenizer revisions. Reject invalid/oversized input before inference; record queue wait separately from load and forward-pass timing. Device selection belongs to server setup, not competing per-client worker reconfiguration.
- Test concurrent clients, overload, deadlines/cancellation, reconnect, missing/failed model and in-flight shutdown. Keep status/validation responsive; timeouts do not interrupt GPU kernels.
- Pin the SDK and advertise only the exercised modern revision; legacy support was explicitly excluded. Source: [rmcp transport/features](https://docs.rs/rmcp/3.8.0/rmcp/) and protocol links in `specs/binaries.md`.
- Tests stay model-free and Rust-only. Historical parity evidence is recorded below; no parity tooling is retained. Pi manual smoke remains required.

## Summary

Bootstrap the separate MCP binary with protocol/status support and shared, bounded local TinyJev inference.

## Review

Review: 242 Rust tests and clippy pass after cleanup. Recipes use specdev-mcp decide; CLI isolation holds. Pi discovery, status and Metal inference are user-verified; closure requested and manual evidence recorded above.

## Findings

- macOS arm64, rustc 1.99.0; release profile opt-level s, thin LTO, one codegen unit, stripped symbols. CLI 2,521,184 bytes; MCP CPU about 9.72 MB, Metal about 10.60 MB. Cached snapshot c559c2f7ea95069f92af8b999f512345bbb87d22: 1,177,432 KiB. No database.
- Final-runtime Metal preload: 463.6 ms; three pairs of concurrent client calls took 164.2/121.8/121.8 ms wall, with warm forward passes about 59.5 ms. Status confirmed one successful model load. Sampled process RSS 1,345,696 KiB, including model; this is not a peak or memory cap. CLI check sample: 0.53 s wall, 9,453,568 bytes maximum RSS; not a controlled cold/warm benchmark.
- Established parity: 15 questions, zero top-choice mismatches; worst difference Metal 0.0025, CPU 0.0012. Validation scaffolding removed at operator request.
- Added MCP-only rmcp for protocol handling, axum for HTTP routing, tokio for asynchronous transport, bounded channels, deadlines and signals. No added dependency reaches CLI. Existing ML dependencies moved to MCP; no new model or database dependency.
- Model-free tests cover validation, busy queue, deadline/cancellation, responsive status, executable HTTP auth/discovery, concurrent clients, reconnect, isolated missing cache and graceful SIGTERM. The missing-cache test caught and fixed Cache::default ignoring HF_HOME; loading now uses Cache::from_env.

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
- 2026-11-04 scope add src/check.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/config.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/decide.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/diag.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/fmt.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/init.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/list.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/main.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/md.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/output.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/quality.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/scan.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/skill.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/stats.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/status.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/task — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/task.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add src/vcs.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add tests/cli.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add tests/fixtures — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add examples/parity/main.rs — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add crates/cli — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add crates/core — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add crates/mcp — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add skills/decide/SKILL.md — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add skills/code-health/SKILL.md — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add references/examples.md — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add justfile — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add prek.toml — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 scope add .mcp.json — Approved combined CLI/core extraction and MCP migration, callers, hooks and Pi setup
- 2026-11-04 set depends ""
- 2026-11-04 draft approved: Implement the plan.
- 2026-11-04 advance draft → ready
- 2026-11-04 scope approved: crates, Cargo.toml, Cargo.lock, tests/fixtures/decide/**, README.md, src/check.rs, src/config.rs, src/decide.rs, src/diag.rs, src/fmt.rs, src/init.rs, src/list.rs, src/main.rs, src/md.rs, src/output.rs, src/quality.rs, src/scan.rs, src/skill.rs, src/stats.rs, src/status.rs, src/task, src/task.rs, src/vcs.rs, tests/cli.rs, tests/fixtures, examples/parity/main.rs, crates/cli, crates/core, crates/mcp, skills/decide/SKILL.md, skills/code-health/SKILL.md, references/examples.md, justfile, prek.toml, .mcp.json
- 2026-11-04 advance ready → in-progress/implement
- 2026-11-04 scope add src — Normalize the combined two-crate migration scope, including removed original paths
- 2026-11-04 scope add tests — Normalize the combined two-crate migration scope, including removed original paths
- 2026-11-04 scope add examples — Normalize the combined two-crate migration scope, including removed original paths
- 2026-11-04 scope add skills — Normalize the combined two-crate migration scope, including removed original paths
- 2026-11-04 scope rm src/check.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/config.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/decide.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/diag.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/fmt.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/init.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/list.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/main.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/md.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/output.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/quality.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/scan.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/skill.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/stats.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/status.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/task — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/task.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm src/vcs.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm tests/cli.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm tests/fixtures — Covered by final two-crate migration scope
- 2026-11-04 scope rm tests/fixtures/decide/** — Covered by final two-crate migration scope
- 2026-11-04 scope rm examples/parity/main.rs — Covered by final two-crate migration scope
- 2026-11-04 scope rm crates/core — Covered by final two-crate migration scope
- 2026-11-04 scope rm skills/decide/SKILL.md — Covered by final two-crate migration scope
- 2026-11-04 scope rm skills/code-health/SKILL.md — Covered by final two-crate migration scope
- 2026-11-04 scope rm references/examples.md — Covered by final two-crate migration scope
- 2026-11-04 scope rm crates — Covered by final two-crate migration scope
- 2026-11-04 advance in-progress/implement → in-progress/verify
- 2026-11-04 advance in-progress/verify → in-progress/review
- 2026-11-04 advance in-progress/review → approval
- 2026-11-05 advance approval → in-progress/fix (revision)
- 2026-11-05 advance in-progress/fix → in-progress/verify
- 2026-11-05 advance in-progress/verify → in-progress/review
- 2026-11-05 advance in-progress/review → approval
- 2026-11-05 advance approval → in-progress/fix (revision)
- 2026-11-05 advance in-progress/fix → in-progress/verify
- 2026-11-05 advance in-progress/verify → in-progress/review
- 2026-11-05 advance in-progress/review → approval
- 2026-11-05 approved: ok let's close the tasks we done.
- 2026-11-05 advance approval → done

---
id: 0049-herdr-client
status: done
scope: [crates/herdr, Cargo.toml, Cargo.lock]
created: 2026-11-21
source: operator 2026-11-21: herdr build step 1 (specs/herdr.md)
---
# Task: herdr client

## Plan

- [x] New workspace member `crates/herdr`, package **`specdev-herdr`** (lib only); deps `serde`, `serde_json`, `thiserror`, all already in the tree. No async, no code generation. Our own client, because herdr publishes none; modelled on herdr's internal `ApiClient` (see Findings)
- [x] Socket resolution: explicit session name → `HERDR_SOCKET_PATH` → `HERDR_SESSION` → default; config dir `$XDG_CONFIG_HOME/herdr`, else `~/.config/herdr` (herdr's own rule), named sessions under `sessions/<name>/herdr.sock`
- [x] Transport: **one `UnixStream` per request**, write one JSON line, read one line, with a read timeout; a missing or refusing socket maps to `ServerNotRunning`
- [x] `connect` pings and checks `protocol == 22`; a mismatch is a typed error naming both versions
- [x] Typed calls for what `ws` and later `agent` need: `ping`, `session.snapshot`, `workspace.create|list|close|focus`, `tab.list|focus`, `layout.apply`, `pane.list|get|process_info|send_input|read`, `agent.list|get|start|send_keys|wait`
- [x] Error type: `Error::Herdr { code, message }` keeping the code as a string, with `is(code)` and `code::*` constants for the codes callers branch on; transport, spawn, and decode errors separate
- [x] `start_server(session)`: spawn `herdr --session <name> server` detached (own process group, null stdio; binary from `SPECDEV_HERDR_BIN` or `PATH`) and wait for `ping` with a deadline
- [x] Tests: unit tests decode recorded responses from the hands-on session (pong, layout_apply, process_info, error bodies) and run requests against an in-thread fake listener; one `#[ignore]` live test creates, applies, reads, and removes a `specdev-test` session

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo test
- [x] cargo clippy --all-targets -- -D warnings
- [x] cargo clippy -p specdev-herdr --all-targets -- -D warnings
- [x] cargo test -p specdev-herdr
- [x] specdev check

## Manual checks

- [x] With herdr 0.9.5 installed, `cargo test -p specdev-herdr -- --ignored` passes and leaves no `specdev-test` session in `herdr session list` — agent: ran it on 2026-11-22, 1 passed in 1.7 s; `herdr session list` then showed no `specdev-test`

## Context

- Wire facts, error codes, and the restart behaviour are in `specs/herdr.md` (Client crate, Hands-on results). The schema is protocol 22, ~110 methods; we type about 20.
- Response types use `#[serde(default)]` and ignore unknown fields, so herdr adding fields doesn't break us; the protocol check guards real changes.
- The fake listener lives only in this crate's tests, which spawn no processes, so the macOS listener-inheritance gotcha (`overview.md`) doesn't apply.
- **Name: `specdev-herdr`.** `specdev` depends on it, so it publishes with the CLI like `specdev-api`; `herdr` is taken on crates.io.

## Findings

Checked 2026-11-22 against `github.com/herdrdev` and crates.io.

- **No official client library.** `herdrdev/herdr` (0.9.5, Apache-2.0) is one binary crate plus `crates/ghostty-vt` (its terminal emulator); no `lib.rs`, so it can't be a dependency. The README points integrators at "the cli and socket api", no SDK.
- **herdr's own client is our design.** `src/api/client.rs` (`ApiClient`) is synchronous: one connection per request, one JSON line out, one line back, send and receive timeouts, socket from a session name or an explicit path. API types live in `src/api/schema.rs`; we copy the shapes we need, not the code.
- **crates.io:** `herdr` is a stale 0.1.0 from the old repo (`ogulcancelik/herdr`, AGPL). `herdr-sdk` (0.0.1, no repository) and `herdr-protocol` (`kosumic/whip`) are third-party and early. **Decision:** depend on none of them.
- **`herdrdev/herdr-core` (`hc`) is a different product**, `publish = false`, not a library for the TUI. It speaks JSON-RPC 2.0 with an OpenRPC schema and promises "the API only grows"; status preview. The desktop app (`herdr-app`) appears to build on it.
- **Measured while building:** `layout.apply` refuses `workspace_id` and `tab_id` together (`invalid_target`); set exactly one. With only `tab_id` it replaces that tab (the live test checks the default tab is gone).
- **Clippy:** plain `cargo clippy` covers only the default member (`crates/cli`), so Acceptance lints `-p specdev-herdr` too.
- **Risk:** the TUI's protocol (22) has no such compatibility promise. If herdr moves the TUI onto herdr-core, we need a second backend. The protocol check at connect and the `Runtime` interface (`specs/swarm.md`) cover that; herdr-core's stable API may become the better target once `hc` covers panes and agents.

## Review

Self-review of the diff against Plan and scope (same session; a fresh-session review is still welcome).

- **Scope:** only `crates/herdr/`, the workspace `Cargo.toml` (one `members` entry, written by `cargo new`), and `Cargo.lock`. No CLI code yet; 0050 wires it in.
- **Design matches the plan:** sync, one connection per request, `field()` unwraps the single named payload of a result, so new herdr fields don't break us. `agent_start` reads only the `agent` field, because its result also carries `argv`.
- **Tests:** 14 unit tests (socket order through an injected env, decoding of recorded answers, framing and errors against an in-thread fake listener) and 1 ignored live test, which caught the `invalid_target` rule.
- **Left for later:** `agent_wait` discards herdr's result body; nothing in 0050/0051 reads it. Build step 3 types it when `specdev agent wait` needs it.

## Spec updates

- `specs/overview.md`: Architecture entry for `crates/herdr`; Dependencies: no new crates.

## Summary

`crates/herdr` (`specdev-herdr`): a blocking Unix-socket client for herdr protocol 22 with typed calls, typed errors, and a detached server start.

## Log

- 2026-11-21 created: herdr client
- 2026-11-21 set source operator 2026-11-21: herdr build step 1 (specs/herdr.md)
- 2026-11-21 scope add crates/herdr — new herdr client crate in the workspace
- 2026-11-21 scope add Cargo.toml — new herdr client crate in the workspace
- 2026-11-21 scope add Cargo.lock — new herdr client crate in the workspace
- 2026-11-22 draft approved: Approved 0049-herdr-client: a blocking Unix-socket client crate specdev-herdr for herdr protocol 22 (typed calls, typed errors, detached server start), our own since herdr publishes none; scope crates/herdr, Cargo.toml, Cargo.lock.
- 2026-11-22 advance draft → ready
- 2026-11-22 scope approved: crates/herdr, Cargo.toml, Cargo.lock
- 2026-11-22 advance ready → in-progress/implement
- 2026-11-22 baseline: .tmuxp.yaml@1f98acb53790, .ws.ron@f87cfdc387be, skills/crew/SKILL.md@5beb9b6ac15b
- 2026-11-22 advance in-progress/implement → in-progress/verify
- 2026-11-22 advance in-progress/verify → in-progress/review
- 2026-11-22 advance in-progress/review → approval
- 2026-11-22 approved: Accepted 0049, 0050, 0051: specdev-herdr client crate for herdr protocol 22; the .ws.ron model and specdev ws status behind the default herdr feature; specdev ws up|down with this repo's .ws.ron in the new format and the AGENTS.md exception.
- 2026-11-22 advance approval → done

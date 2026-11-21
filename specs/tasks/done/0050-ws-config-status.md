---
id: 0050-ws-config-status
status: done
scope: [crates/cli/src/ws.rs, crates/cli/src/ws, crates/cli/src/main.rs, crates/cli/Cargo.toml, Cargo.lock, crates/cli/tests/cli.rs, crates/cli/src/calllog.rs]
created: 2026-11-21
source: operator 2026-11-21: herdr build step 2, part 1 (specs/herdr.md)
depends: [0049-herdr-client]
---
# Task: ws config status

## Plan

- [x] Cargo feature `herdr` in `crates/cli`, **on by default**, enabling the `specdev-herdr` dependency and the `ws` command; without it the command is absent
- [x] Add `ron` for `.ws.ron`; measure the release binary before and after and record it in Findings
- [x] Module `crates/cli/src/ws.rs` (clap subcommand enum, `status` only here) with children `ws/config.rs` (the model) and `ws/status.rs`
- [x] Model per `specs/herdr.md` (Session file): `session`, `workspace (label, cwd)`, `environment`, `tabs` with `label`, `focus`, and a layout tree of `Split(Right|Down, ratio, first, second)`, `Cmd`, `Agent(name, kind, args, env)`, `Shell`. Unknown fields are refused, so the old rmux format names its stray `windows`
- [x] Validation: syntax errors carry `.ws.ron:line:col`; rule errors name the tab or agent (serde gives no positions after parsing). Rules: ratio in (0, 1), unique tab labels, unique pane labels, agent names matching herdr's `[a-z][a-z0-9_-]{0,31}`, `kind` non-empty, at most one `focus`, a session name usable as a directory
- [x] Pane labels derived per leaf (agent name; `<tab>` or `<tab>.<n>` in tree order), and the merged env per leaf; one function (`WsFile::leaves`), shared with 0051
- [x] `specdev ws status`: one `session.snapshot` call, then per `.ws.ron` tab and leaf: present or missing, pane id, agent state; plus panes in the workspace that the file doesn't describe. No foreground process: that would cost one call per pane. `server_not_running` is a normal "session stopped" report, exit 0. Text, JSON, and TOON through the `Report` trait
- [x] Tests: unit tests for parsing, validation, labels, env merge, and the status report built from a recorded snapshot; e2e in `tests/cli.rs` for a missing `.ws.ron`, an invalid one, and a stopped session (no herdr needed: `isolated()` sets `XDG_CONFIG_HOME` to the tempdir and removes `HERDR_*`)

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --no-default-features
- [x] cargo test
- [x] cargo test --all-features
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check

## Manual checks

- [x] `specdev ws status` against the operator's running `specdev` herdr session reads sensibly in text and `--format toon` — user: pasted the text report (all 5 tabs, crew agents idle) and the "workspace specdev: missing" report after `ws down`; agent: ran `specdev ws status --format toon` on the rebuilt session (w2), all tabs and panes listed, no extra panes

## Context

- The status report is computed from a snapshot by a pure function, so it is tested without herdr.
- `.ws.ron` names its session explicitly, so `ws` always targets that session, even when run inside a pane of another herdr session.
- This repo's own `.ws.ron` stays in the old rmux format until 0051; until then `ws status` reports it as invalid, which is expected.

## Findings

- **Binary size (release, macOS arm64):** 2,720,544 → 2,982,320 bytes with the `herdr` feature (+256 KB for `ron` and `specdev-herdr`); `--no-default-features --features service` builds the identical 2,720,544.
- **`ron` 0.12** (MIT OR Apache-2.0; deps `serde`, `base64`, `bitflags`, `typeid`). Parsed with the `IMPLICIT_SOME` extension, so optional fields take plain values (`cwd: "."`, not `Some(".")`). Rejected: TOML or YAML for the session file, because `.ws.ron` already exists in this format and the operator keeps it.
- **Scope:** `crates/cli/src/calllog.rs` was added: the call log names every `Error` variant, and `Herdr` needs its arm.

## Review

Self-review of the diff against Plan and scope (same session).

- **Matches the plan**, with two deliberate cuts written into Plan: rule errors name the tab or agent rather than a line, and status shows no foreground process.
- **Isolation:** every e2e test now runs with `XDG_CONFIG_HOME` in its tempdir and no `HERDR_*`, so no test can reach a real herdr session; the `ws` e2e tests sit in a module gated on the `herdr` feature.
- **Not exercised against a live session yet:** the e2e tests cover a stopped session only. The status path against running herdr is checked end to end in 0051, and by the Manual check.

## Spec updates

- `specs/overview.md`: Architecture entry for `ws.rs`; Dependencies entry for `ron` with the measured size.

## Summary

`.ws.ron` model with validation, and `specdev ws status` comparing it with the live herdr session, behind the default `herdr` feature.

## Log

- 2026-11-21 created: ws config status
- 2026-11-21 set source operator 2026-11-21: herdr build step 2, part 1 (specs/herdr.md)
- 2026-11-21 set depends 0049-herdr-client
- 2026-11-21 scope add crates/cli/src/ws.rs — ws command, .ws.ron model, herdr feature
- 2026-11-21 scope add crates/cli/src/ws — ws command, .ws.ron model, herdr feature
- 2026-11-21 scope add crates/cli/src/main.rs — ws command, .ws.ron model, herdr feature
- 2026-11-21 scope add crates/cli/Cargo.toml — ws command, .ws.ron model, herdr feature
- 2026-11-21 scope add Cargo.lock — ws command, .ws.ron model, herdr feature
- 2026-11-21 scope add crates/cli/tests/cli.rs — ws command, .ws.ron model, herdr feature
- 2026-11-22 draft approved: Approved 0050-ws-config-status: the .ws.ron model with validation and specdev ws status behind a default herdr cargo feature, adding the ron crate; scope crates/cli/src/ws.rs, crates/cli/src/ws, crates/cli/src/main.rs, crates/cli/Cargo.toml, Cargo.lock, crates/cli/tests/cli.rs.
- 2026-11-22 advance draft → ready
- 2026-11-22 scope approved: crates/cli/src/ws.rs, crates/cli/src/ws, crates/cli/src/main.rs, crates/cli/Cargo.toml, Cargo.lock, crates/cli/tests/cli.rs
- 2026-11-22 advance ready → in-progress/implement
- 2026-11-22 baseline: .tmuxp.yaml@1f98acb53790, .ws.ron@f87cfdc387be, Cargo.toml@9edd87a7838d, crates/herdr/Cargo.toml@e7aa24393dff, crates/herdr/src/client.rs@638a3037e266, crates/herdr/src/error.rs@e7a8575d8f6a, crates/herdr/src/lib.rs@294ddc6a8d5d, crates/herdr/src/server.rs@57e99b1e1e25, crates/herdr/src/socket.rs@423de9801f23, crates/herdr/src/types.rs@6e27118365f6, crates/herdr/tests/live.rs@17f307f50a34, skills/crew/SKILL.md@5beb9b6ac15b
- 2026-11-22 scope add crates/cli/src/calllog.rs — the call log classifies every Error variant; Herdr needs its arm
- 2026-11-22 advance in-progress/implement → in-progress/verify
- 2026-11-22 advance in-progress/verify → in-progress/review
- 2026-11-22 advance in-progress/review → approval
- 2026-11-22 approved: Accepted 0049, 0050, 0051: specdev-herdr client crate for herdr protocol 22; the .ws.ron model and specdev ws status behind the default herdr feature; specdev ws up|down with this repo's .ws.ron in the new format and the AGENTS.md exception.
- 2026-11-22 advance approval → done

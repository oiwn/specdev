---
id: 0051-ws-up-down
status: done
scope: [crates/cli/src/ws.rs, crates/cli/src/ws, crates/cli/tests/cli.rs, .ws.ron, AGENTS.md]
created: 2026-11-21
source: operator 2026-11-21: herdr build step 2, part 2 (specs/herdr.md)
depends: [0050-ws-config-status]
---
# Task: ws up down

## Plan

- [x] `specdev ws up` on a fresh session, a fixed sequence: start the session's server if it is stopped; create the workspace; one `layout.apply` per tab from `.ws.ron`; type each `Cmd` into its pane; launch each `Agent` (the crew), then wait for each to settle (idle, blocked, or done; 60 s) and report its state; focus the `focus` tab. Prints each step. **Builds only from scratch:** no repair, no restore (later work)
- [x] `ws up` when the workspace already exists: build nothing. If the crew agents are live, just attach. If they aren't (for example herdr restored the layout after a reboot, with every pane a bare shell), say so and suggest `specdev ws down && specdev ws up`
- [x] Attach: after `up`, replace the process with `herdr session attach <name>` when stdout is a terminal and the format is text, else print that command; `--no-attach` skips it
- [x] `specdev ws down`: one `workspace.close`, herdr's own teardown: it closes every pane and kills its processes, agents included (measured 2026-11-22). The session server keeps running, so the next `up` starts fresh
- [x] Errors from herdr reach the user with their code (`agent_pane_busy`, `agent_name_taken`, …) and the leaf they came from (`crew/coder: herdr: …`)
- [x] Move this repo's `.ws.ron` to the new format: tabs `spec`, `crew` (orch, coder, tester), `code`, `cmd`, `files`; coder and tester use opencode's configured model (operator 2026-11-22)
- [x] `AGENTS.md` Design principles: specdev may start herdr and the agents listed in `.ws.ron`, behind the `herdr` feature; the core stays agent-agnostic
- [x] Tests: unit tests for the plan built from `.ws.ron` (layout trees, env, cwd, agents) and for the "already up" decision (absent, live, stale); e2e for `up --no-attach` and `down` failing cleanly with no herdr

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --no-default-features
- [x] cargo test
- [x] cargo test --all-features
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check

## Manual checks

- [x] In a real terminal: `specdev ws up` from this repo builds the layout with the crew running and attaches; a second `up` only attaches — user: "ok it works i'm in session and layout is great", "second ws up - works fine"
- [x] `specdev ws down` stops the agents and closes the workspace without touching other herdr sessions — user: pasted `ws down` ("closed workspace specdev (w1); herdr session specdev keeps running") and the following `ws status` ("workspace specdev: missing"); "ok i up again no problems"

## Context

- **No restore in this version** (operator 2026-11-22); it comes after the first version.
- Readiness: the socket's `agent.start` returns while the launch is pending, so `up` follows it with `agent.wait` (see Findings). Agents start idle: nobody prompts them in this task.
- `up` reads one `session.snapshot` only to decide absent, live, or stale; `ws status` (0050) shows the full comparison.
- **Crew skill:** placeholder in `skills/crew/SKILL.md`, unbundled; it's written with the role templates (`specs/herdr.md`, build step 4).
- **Decision: `down` keeps the session server running.** Stopping it would make herdr restore the old layout as bare shells on the next start; after `workspace.close` the next `up` starts clean. To stop everything: `herdr session stop <name>`.
- Afterwards the operator retires the dotfiles rmux reader.

## Findings

- **End to end on a scratch session** (2026-11-22, `specdev-scratch`: orch on claude, coder on opencode, two `Cmd` tabs, one `Shell`). The fresh `up` took 4.1 s with correct tabs, labels, cwd, env, and commands; a second `up` only attached; `ws status` showed every leaf; `down` left no agents. The session was then deleted; no other session was touched.
- **herdr quirks found here** (now in `specs/herdr.md` Gotchas): the socket's `agent.start` returns while the launch is pending, hence the settle wait; Claude Code shows as `blocked` on its trust dialog in a folder it hasn't seen.

## Review

Self-review of the diff against Plan and scope (same session).

- **Plan vs build:** one addition, the settle wait after launching agents, which the live run showed was needed. The pure parts (`plan`, `existing`) are unit-tested; the herdr calls are covered by the scratch run.
- **Risk:** `Cmd` input is typed right after `layout.apply`, before the shell may have drawn its prompt. The pty buffers it and every command ran in the scratch run, but a slow shell init could reorder output. Watch for it in the manual check.

## Spec updates

- Done: `specs/overview.md` (CLI list, `ws` modules), `specs/herdr.md` (build steps 1–2, Gotchas), `specs/factory.md` (Direction exception).

## Summary

`specdev ws up|down` build the herdr workspace from `.ws.ron` with the crew running, and tear it down; the repo moves off rmux.

## Log

- 2026-11-21 created: ws up down
- 2026-11-21 set source operator 2026-11-21: herdr build step 2, part 2 (specs/herdr.md)
- 2026-11-21 set depends 0050-ws-config-status
- 2026-11-21 scope add crates/cli/src/ws.rs — ws up/down, move the repo's .ws.ron to the new format, relax the launch principle
- 2026-11-21 scope add crates/cli/src/ws — ws up/down, move the repo's .ws.ron to the new format, relax the launch principle
- 2026-11-21 scope add crates/cli/tests/cli.rs — ws up/down, move the repo's .ws.ron to the new format, relax the launch principle
- 2026-11-21 scope add .ws.ron — ws up/down, move the repo's .ws.ron to the new format, relax the launch principle
- 2026-11-21 scope add AGENTS.md — ws up/down, move the repo's .ws.ron to the new format, relax the launch principle
- 2026-11-22 draft approved: Approved 0051-ws-up-down: specdev ws up (fresh build from .ws.ron, crew agents started, attach) and ws down (workspace.close), this repo's .ws.ron in the new format, and the AGENTS.md principle change; scope crates/cli/src/ws.rs, crates/cli/src/ws, crates/cli/tests/cli.rs, .ws.ron, AGENTS.md.
- 2026-11-22 advance draft → ready
- 2026-11-22 scope approved: crates/cli/src/ws.rs, crates/cli/src/ws, crates/cli/tests/cli.rs, .ws.ron, AGENTS.md
- 2026-11-22 advance ready → in-progress/implement
- 2026-11-22 baseline: .tmuxp.yaml@1f98acb53790, Cargo.lock@5f1df50e63fa, Cargo.toml@9edd87a7838d, crates/cli/Cargo.toml@a2c09e0cbe13, crates/cli/src/calllog.rs@6d0e6a3bca3f, crates/cli/src/main.rs@9eb23834057a, crates/herdr/Cargo.toml@e7aa24393dff, crates/herdr/src/client.rs@638a3037e266, crates/herdr/src/error.rs@e7a8575d8f6a, crates/herdr/src/lib.rs@294ddc6a8d5d, crates/herdr/src/server.rs@57e99b1e1e25, crates/herdr/src/socket.rs@423de9801f23, crates/herdr/src/types.rs@6e27118365f6, crates/herdr/tests/live.rs@17f307f50a34, skills/crew/SKILL.md@5beb9b6ac15b
- 2026-11-22 advance in-progress/implement → in-progress/verify
- 2026-11-22 advance in-progress/verify → in-progress/review
- 2026-11-22 advance in-progress/review → approval
- 2026-11-22 approved: Accepted 0049, 0050, 0051: specdev-herdr client crate for herdr protocol 22; the .ws.ron model and specdev ws status behind the default herdr feature; specdev ws up|down with this repo's .ws.ron in the new format and the AGENTS.md exception.
- 2026-11-22 advance approval → done

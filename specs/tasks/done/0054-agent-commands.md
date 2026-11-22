---
id: 0054-agent-commands
status: dropped
scope: [crates/cli/src/agent.rs, crates/cli/src/agent, crates/cli/src/main.rs, crates/herdr/src, crates/cli/tests/cli.rs, crates/cli/Cargo.toml]
created: 2026-11-22
source: operator 2026-11-22: specdev shortcuts for multi-step herdr processes (herdr build step 3, cut down)
depends: [0053-agent-context-and-tui-quit]
---
# Task: agent commands

## Context

The orchestrator calls the `herdr` CLI directly for one-step things. Multi-step processes get `specdev` shortcuts (operator 2026-11-22): clearing a worker took a hand-run sequence on 2026-11-22 and hit a race (`agent_name_taken` after the shell was already idle). Design and measurements: `specs/herdr.md` (Phase 0 trial, Context resets, build step 3) and `specs/swarm.md` (Context lifetime). Behind the `herdr` feature; every command supports `--format text|json|toon`; agents resolve in the `.ws.ron` session, as `ws` does.

## Plan

- [ ] `specdev agent status`: each agent's name, kind, state, pane, and session id. Add `agent_session` to `Agent` in `crates/herdr/src/types.rs` (herdr already returns it).
- [ ] `specdev agent fresh <name>`:
  1. Refuse unless the agent is `idle` or `done`.
  2. `SIGTERM` the foreground pid from `pane_process_info`.
  3. Wait until `ProcessInfo::at_shell()` **and** the name has left `agent_list` (10 s each).
  4. `agent_start` with the same name, kind, and pane (60 s).
  5. Report each step's time.

  A failed wait names the step. `libc::kill` sends the signal; `libc` is already in `Cargo.lock` through dependencies, so the new direct dependency adds no crate.
- [ ] `specdev agent prompt <name> <text>`: refuse while the agent is `working` or `blocked` and say why. Send `agent.prompt` (add `Client::agent_prompt`), then confirm `working` within 15 s, or report that the prompt was queued but never started.
- [ ] `specdev agent wait <name> --timeout <dur>`: until `idle`, `done`, or `blocked`; returns at once when the agent is already there. Exits 0 on a settled state; non-zero with a message on timeout. Meant as a background command after `agent prompt`.
- [ ] An `AgentSession` trait (`specs/herdr.md`, build step 3) with `session_id` and `fresh`; one implementation (the pid route), used for every agent kind for now. `context_tokens` and prompting by session id stay later work.
- [ ] Tests:
  - unit: the refusal decisions (state → allowed, or the reason);
  - unit: the fresh step order over injected process and agent snapshots;
  - e2e: each command fails cleanly with no herdr running, as the `ws` tests do.
- [ ] `specs/herdr.md`: mark build step 3 as partly done, listing these commands and what is left (`start`, `stop`, `restart`, `assign`).

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --no-default-features
- [ ] cargo test
- [ ] cargo test --all-features
- [ ] cargo clippy --all-targets -- -D warnings
- [ ] specdev check

## Manual checks

- [ ] On the `task_0052` stand, `specdev agent fresh s-coder` clears one worker with no `agent_name_taken`, and `specdev agent prompt s-coder "…"` followed by `specdev agent wait s-coder --timeout 2m` returns when the turn ends.

## Log

- 2026-11-22 created: agent commands
- 2026-11-22 set source operator 2026-11-22: specdev shortcuts for multi-step herdr processes (herdr build step 3, cut down)
- 2026-11-22 set depends 0053-agent-context-and-tui-quit
- 2026-11-22 scope add crates/cli/src/agent.rs — clap subcommands and dispatch
- 2026-11-22 scope add crates/cli/src/agent — status, fresh, prompt, wait
- 2026-11-22 scope add crates/cli/src/main.rs — the Agent command
- 2026-11-22 scope add crates/herdr/src — Agent.agent_session, Client::agent_prompt
- 2026-11-22 scope add crates/cli/tests/cli.rs — e2e: commands fail cleanly without herdr
- 2026-11-22 scope add crates/cli/Cargo.toml — libc for kill, if approved
- 2026-11-22 dropped: operator 2026-11-22: specdev does not manage agents; herdr does (agent prompt/wait, /new, /compact); recipes live in skills/orchestrator

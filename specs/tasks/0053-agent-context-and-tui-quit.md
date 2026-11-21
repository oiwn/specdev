---
id: 0053-agent-context-and-tui-quit
status: in-progress
stage: implement
scope: [crates/cli/src/tui/mod.rs, crates/cli/src/tui/render.rs, crates/cli/src/config.rs]
created: 2026-11-22
source: operator 2026-11-22: agent context handling (specs/swarm.md, Context lifetime) + roadmap TUI quit confirmation
---
# Task: agent context and tui quit

## Context

Two parts in one task (operator 2026-11-22). **Part A** settles the open problems in `specs/swarm.md` (Context lifetime): workers held 47.3K and 56.2K of context after one task each, and nothing resets it. **Part B** is the roadmap item "TUI quit confirmation": `q` and Esc in the files pane quit at once, so a stray Esc closes the viewer. The roadmap planned B for after the tui-realm refactor ([0048](0048-tui-realm-refactor.md)), but delete already has a working y/n prompt (`confirm`, `[tui] confirm_delete` in `crates/cli/src/tui/mod.rs`), so B reuses it now.

## Plan

**Part A — agent context (research and decision, no code):**

- [x] **opencode, measured on the `task_0052` stand, not the live crew:** how to get a fresh session in a running pane. Try opencode's new-session command sent with `herdr agent prompt` or `send-keys`, and `ctrl+c` then `herdr agent start` in the same pane. For each, record whether context drops to its start size, how long it takes, and the herdr state it ends in.
- [x] **Claude Code:** how the orchestrator can learn its own context size (status line, `/context`, or herdr), and whether it can start compaction itself, or must ask the operator to run `/compact`. Docs plus one try on the stand's Claude agent.
- [x] **Per-session-id route for opencode, measured on the stand** (operator 2026-11-22: no `ctrl+c` or typed-command crutches, no per-worker server; opencode first, behind an interface). Measure:
  - each worker's session id from herdr's `agent_session`;
  - quitting one worker by the pid from `herdr pane process-info`, then `agent start` again;
  - whether `tui.command.execute app.exit` and a session `DELETE` reach one TUI or all;
  - context size through the `opencode api` session routes;
  - prompting through `POST /api/session/<id>/prompt`.
- [x] **Decide and write it up** in `specs/swarm.md` (Context lifetime): the orchestrator's context is operator-managed for now; workers get a fresh session at each new task through an `AgentSession` interface (opencode first). Measured facts go to `specs/herdr.md` (Context resets); the interface goes to build step 3.

**Part B — TUI quit confirmation:**

- [ ] `q`, and Esc when it would quit (files pane, no list or doc to leave), ask `quit? y / n` in the notice bar, the same way delete asks. `y` quits; any other key cancels with the notice `staying`. Ctrl-C and Ctrl-D still quit at once. The "TUI quit confirmation" item comes off `specs/roadmap.md`.
- [ ] `[tui] confirm_quit` in `specdev.toml`, default `true`; `false` restores today's instant quit. It is listed in the commented config template next to `confirm_delete`.
- [ ] The pending confirmation becomes one value covering delete and quit (for example `enum Pending { Delete(line, text), Quit }`), so both prompts can't be open at once. The status line shows `y quit · any other key stays` while the quit prompt is open, and the help screen mentions the prompt.
- [ ] Tests: `q` and Esc ask, then `y` quits and another key stays; Ctrl-C quits at once; `confirm_quit = false` quits at once; the config default is on. The existing delete-confirm tests pass unchanged.

## Findings

- **Measured by the tester** on the `task_0052` stand (two runs, 139 s and 89 s; Claude Code v2.1.323, opencode on DeepSeek V4.1 Flash). The results are in `specs/herdr.md` (Phase 0 trial, Context resets), and the decisions in `specs/swarm.md` (Context lifetime).
- **Claude's status line carries context usage:** the stand's status line showed `ctx:95%` (percent remaining; `/context` said 5% used), while `agent list` exposes nothing. So a status-line script can write the number to a file for the orchestrator to read; not built or tried.
- **Not measured:** the exact `/new` switch time (checked only at 4 s); compaction of a 47–56K worker context; the orchestrator's self-triggered background compact.
- **Per-session-id run** (tester, third stand run, 159 s, after read-only checks by the orchestrator). The results are in `specs/herdr.md` (Context resets, "opencode by session id"):
  - quit by pid (527 ms, only that TUI);
  - restart (3.9 s to `idle`);
  - `DELETE` (resets one TUI but erases the session);
  - prompt by session id (works);
  - footer = last turn's tokens.
- **Not measured:** whether `app.exit` would reach every TUI. `tui.command.execute` can't be called from `opencode api`, and its commands don't include `app.exit`.

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --no-default-features
- [ ] cargo test
- [ ] cargo test --all-features
- [ ] cargo clippy --all-targets -- -D warnings
- [ ] specdev check

## Manual checks

- [ ] `specdev tui` in a real terminal: `q` and Esc on the files pane ask, `n` stays, `y` quits; Ctrl-C quits at once.
- [ ] `specs/swarm.md`, Context lifetime: states the fresh-session rule for workers and the orchestrator's compression setting (file, keys, default), each backed by a measured result.

## Log

- 2026-11-22 created: agent context and tui quit
- 2026-11-22 set source operator 2026-11-22: agent context handling (specs/swarm.md, Context lifetime) + roadmap TUI quit confirmation
- 2026-11-22 scope add crates/cli/src/tui/mod.rs — q and Esc ask before quitting; pending confirm covers delete and quit
- 2026-11-22 scope add crates/cli/src/tui/render.rs — help lists the quit prompt; test App gets the new field
- 2026-11-22 scope add crates/cli/src/config.rs — [tui] confirm_quit, default on
- 2026-11-22 draft approved: Approved 0053-agent-context-and-tui-quit: measured fresh-session and context-compression approach for opencode and Claude written as decisions in specs/swarm.md, plus a y/n quit confirmation in specdev tui behind [tui] confirm_quit (default on); scope crates/cli/src/tui/mod.rs, crates/cli/src/tui/render.rs, crates/cli/src/config.rs.
- 2026-11-22 advance draft → ready
- 2026-11-22 scope approved: crates/cli/src/tui/mod.rs, crates/cli/src/tui/render.rs, crates/cli/src/config.rs
- 2026-11-22 advance ready → in-progress/implement
- 2026-11-22 baseline: crates/cli/src/ws.rs@89fbf11a9d8c, crates/cli/src/ws/progress.rs@b9de21c2f1a7, crates/cli/src/ws/up.rs@3066935b7220

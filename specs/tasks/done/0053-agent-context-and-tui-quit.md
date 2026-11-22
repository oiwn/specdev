---
id: 0053-agent-context-and-tui-quit
status: done
scope: [crates/cli/src/tui/mod.rs, crates/cli/src/tui/render.rs, crates/cli/src/config.rs]
created: 2026-11-22
source: operator 2026-11-22: agent context handling (specs/swarm.md, Context lifetime) + roadmap TUI quit confirmation
---
# Task: agent context and tui quit

## Context

Two parts in one task (operator 2026-11-22). **Part A:** workers held 47.3K and 56.2K of context after one task each, and nothing reset it (`specs/swarm.md`, Context lifetime). **Part B:** the roadmap's "TUI quit confirmation": a stray `q` or Esc closed the viewer. It reuses delete's existing y/n prompt now, before the tui-realm refactor ([0048](0048-tui-realm-refactor.md)).

## Plan

**Part A — agent context (research and decision, no code):**

- [x] **opencode on the `task_0052` stand:** fresh session via typed `/new` and via `ctrl+c` plus `agent start`; context size, time, and herdr state for each.
- [x] **Claude Code:** how the orchestrator can see its own context size, and whether it can compact itself.
- [x] **Per-session-id route for opencode on the stand:** session ids from herdr, quit by pid then `agent start`, session `DELETE`, `tui.*` reach, context size and prompting through `opencode api`.
- [x] **Decide and write it up** in `specs/swarm.md` (Context lifetime): the orchestrator's context is operator-managed for now; workers get a fresh session at each new task with `herdr agent prompt <name> "/new"` (operator 2026-11-22: herdr handles it, no specdev machinery for now), with the pid restart as the measured fallback. Measured facts go to `specs/herdr.md` (Context resets).

**Part B — TUI quit confirmation:**

- [x] `q`, and Esc when it would quit (files pane, no list or doc to leave), ask `quit? y / n` in the notice bar, the same way delete asks. `y` quits; any other key cancels with the notice `staying`. Ctrl-C and Ctrl-D still quit at once. The "TUI quit confirmation" item comes off `specs/roadmap.md`.
- [x] `[tui] confirm_quit` in `specdev.toml`, default `true`; `false` restores today's instant quit. It is listed in the commented config template next to `confirm_delete`.
- [x] The pending confirmation becomes one value covering delete and quit (for example `enum Pending { Delete(line, text), Quit }`), so both prompts can't be open at once. **Fix rounds (operator 2026-11-22):**
  - a pending quit or delete opens a centered modal: rounded `theme.dialog` border, centered question, and the key line `y yes   n no   esc cancel` (`y` green, `n` orange-red);
  - only `y` confirms; `n` or Esc closes it; other keys are ignored.
- [x] Tests: `q` and Esc ask, then `y` quits and another key stays; Ctrl-C quits at once; `confirm_quit = false` quits at once; the config default is on. The existing delete-confirm tests pass unchanged.

## Findings

- **Part A:** three stand runs by the tester (139 s, 89 s, 159 s), plus read-only API checks and the first live fresh of coder by the orchestrator. Every result is in `specs/herdr.md` (Phase 0 trial, Context resets), and the decisions are in `specs/swarm.md` (Context lifetime).
- **Not measured:** compaction of a 47–56K worker context; whether `app.exit` reaches every TUI (it can't be called from `opencode api`).
- **Part B** (coder, fresh session, 103 s): `App::start_quit` posts `Pending::Quit` behind `[tui] confirm_quit`; `Pending` (`Delete` or `Quit`) is the one confirmation slot.

### Part B fix

- Coder, two rounds (75 s, 94 s): `draw_confirm` in `render.rs`; `on_key` acts only on `y`, `n`, Esc while a confirmation is open. Tests cover the key line, its centering and colors, `n`/Esc closing, `j` ignored, and `y` confirming.

## Summary

Agent context reset decided and measured (orchestrator operator-managed; opencode workers fresh per task with `herdr agent prompt <name> "/new"`, `/compact` for long rounds), and `specdev tui` asks y/n before `q` or Esc quits, behind `[tui] confirm_quit`.

## Review

- Part B matches its Plan and scope; delete tests pass unchanged except the type name.
- **Fix round:** the y/n modal (`draw_confirm`) serves quit and delete; `centered()` now takes a width, and help keeps its 60% box.
- **Behavior change, intended:** Ctrl-C and Ctrl-D are checked before an open prompt, so Ctrl-C during a delete prompt now quits instead of cancelling it.
- Part A's decision was revised twice on operator direction; earlier routes stay in `specs/herdr.md` as measured fallbacks.

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --no-default-features
- [x] cargo test
- [x] cargo test --all-features
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check

## Manual checks

- [x] `specdev tui` in a real terminal: `q` and Esc on the files pane open the y/n dialog with a colored `y`/`n`; `n` and Esc close it, other keys do nothing, `y` quits; Ctrl-C quits at once; `d` on a remark shows the same dialog. — user: "now we're talking! looks good"
- [x] `specs/swarm.md`, Context lifetime: says the orchestrator's context is operator-managed, and names the worker mechanism (`/new` for a new task, `/compact` for a long round, both through `herdr agent prompt`; the pid restart as fallback), each backed by a measured result. — user: "Checked, close"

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
- 2026-11-22 advance in-progress/implement → in-progress/verify
- 2026-11-22 advance in-progress/verify → in-progress/review
- 2026-11-22 advance in-progress/review → approval
- 2026-11-22 advance approval → in-progress/fix (revision)
- 2026-11-22 baseline: skills/orchestrator/SKILL.md@169b72eedbb7
- 2026-11-22 advance in-progress/fix → in-progress/verify
- 2026-11-22 advance in-progress/verify → in-progress/review
- 2026-11-22 advance in-progress/review → approval
- 2026-11-22 advance approval → in-progress/fix (revision)
- 2026-11-22 baseline: skills/orchestrator/SKILL.md@169b72eedbb7
- 2026-11-22 advance in-progress/fix → in-progress/verify
- 2026-11-22 advance in-progress/verify → in-progress/review
- 2026-11-22 advance in-progress/review → approval
- 2026-11-22 approved: Accepted 0053-agent-context-and-tui-quit: agent context handling decided from measurements (orchestrator operator-managed; opencode workers get /new per task and /compact for long rounds through herdr agent prompt, pid restart as fallback), and a quit confirmation in specdev tui behind [tui] confirm_quit (default on): a centered modal, shared with delete, where only y confirms and n or Esc cancels.
- 2026-11-22 advance approval → done

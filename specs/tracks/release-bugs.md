# Track: release bugs

## Goal

Collect the bugs that must be fixed before the next release in one place, then fix them unit by unit. **Not started:** bugs are only recorded for now; fixing and testing come later, when the operator says so.

## State

- Two known bugs, both found in the phase 0 trial on 2026-11-22 (`specs/herdr.md`, Phase 0 trial). Nothing fixed yet.

## Decisions

- **One unit per bug.** Each unit names the evidence and the test that would have caught it; its Plan is written when it becomes current.
- New bugs go here as new units. Bugs that are part of an open task (for example the website check in [0047](../tasks/0047-website-pages-deploy.md)) stay with that task.

## Units

### ws up agent start races the pane shell

**Goal:** `specdev ws up` starts every agent in a fish-shell pane without `agent_pane_busy`.

- **Evidence:** on the `task_0052` stand, `ws up` failed 5 of 5 at the first agent with `error: crew/s-orch: herdr: agent_pane_busy: agent target pane w1:p2 is not an available shell`. The pane showed an idle shell seconds later, and a manual `herdr agent start` into it succeeded. It passed with `SHELL=/bin/zsh`.
- **Cause (likely):** `build` calls `agent.start` right after `layout.apply`, before a slow shell (fish) reaches its prompt.
- **Direction:** before each `agent.start`, wait until the pane's shell is idle (`pane.process_info`: `foreground_process_group_id == shell_pid`), with a timeout and a clear error. Code: `crates/cli/src/ws/up.rs` (`build`).

### ws up error lands on an open wait line

**Goal:** an error during `ws up` starts on its own line.

- **Evidence:** review of [0052](../tasks/done/0052-ws-up-progress.md): if `start_server` or a settle wait fails while a live wait line is on screen (no trailing newline), the error goes to stderr right after it, on the same line.
- **Direction:** end the open line (newline or clear) before returning an error from live mode. Code: `crates/cli/src/ws/progress.rs`, `crates/cli/src/ws/up.rs`. Cosmetic.

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --no-default-features
- [ ] cargo test
- [ ] cargo test --all-features
- [ ] cargo clippy --all-targets -- -D warnings
- [ ] specdev check

## Learned

## Checkpoints

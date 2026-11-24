---
id: 0045-tui-milestone-2
status: draft
scope: [src/tui, tests/cli.rs, skills/specdev/references/config.md]
created: 2026-11-17
source: specs/ideas.md TUI simple interface; operator 2026-11-17; follow-ups recorded in 0043
depends: [0043-tui-viewer, 0048-tui-realm-refactor]
---
# Task: tui milestone 2

## Plan

- [ ] Search with `/` in whichever pane has focus, per file (searching across files is out of scope)
  - **Files pane:** the list filters as you type. Fuzzy, fzf-style match: the query's letters appear in order in the label (task id + slug, plus the task title), case-insensitive. Rank by consecutive letters matched, letters at a word start (after `-`, `_`, a space, or a digit run), then shorter labels, so `45` finds `0045` first.
  - **View:** vim-like search over the rendered text, not the raw Markdown: matches highlighted, `n`/`N` next/previous, Esc clears. `→` selects the block holding the current match (the usual bordered selection, or the item inside a list) and Enter opens the comment modal on it; no new keys past `/`, `n`, `N`.
- [ ] **Frontmatter rendering** in the view (replaces the task-state pane idea, which would repeat what the view shows): keys and values in distinct styles; `status` color-coded like the files list (in-progress, approval, ready, blocked); `scope` and `depends` as short lists; dates muted
- [ ] **Dashboard screen**, a single view over the project: Tab toggles **Browse ⇄ Dashboard** (←/→ and Enter already move between panes, so Tab is free)
  - Contents: open tasks grouped by status, tracks with their current unit, open `^^^` counts per file, `ctx.md` progress — the data `specdev status` already computes, reused rather than recomputed.
  - Enter on a row opens that file on the Browse screen.
- [ ] **Task actions modal:** the TUI does the human's pipeline steps, not only remarks
  - A modal form: the action, its legal targets, and a one-line input for the note, reason, or approval string (actions need reasoning).
  - Actions: approve a draft, accept and close with `done`, block, drop. Stage moves during work stay the agent's.
  - Calls the same code as the CLI (`task approve`, `advance`, `block`, `drop`, `done`) under the project lock, and shows a refused gate's message in the modal.
  - **Later, with the swarm mailbox** (`specs/swarm.md`, phase 3): an approval, or a remark that needs attention, is also reported to the orchestrator's mailbox. Not in this task, since the mailbox doesn't exist yet.

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo test
- [ ] cargo clippy --all-targets -- -D warnings
- [ ] specdev check

## Manual checks

- [ ] Search, frontmatter rendering, the dashboard, and the actions modal tried in a live terminal — user: "…"

## Context

The ideas.md "TUI simple interface" entry became milestone 1 in 0043 (browser, block view, item mode, remarks). 0043 recorded the later work: search, a task-state pane, and dashboard views; its pane/widget split keeps them additive. Code lives in `crates/cli/src/tui/`. Scope and plan are a first cut for operator review.

**Decision: no Jev in the TUI.** Jev is used at the orchestration level (the `Decider` backend in `specs/swarm.md`); specdev provides the uniform interface to it.

Already shipped as direct fixes, outside this task: PageUp/PageDown page the files pane or the view; ←/→ move between panes and into lists, `[`/`]` jump groups; the comment box is wider and taller with inner padding; `e` edits a remark, `c` reopens an open one instead of stacking, and `d` deletes one (y/n confirm, `[tui] confirm_delete`).

## Log

- 2026-11-17 created: tui milestone 2
- 2026-11-17 set source specs/ideas.md TUI simple interface; operator 2026-11-17; follow-ups recorded in 0043
- 2026-11-17 set depends 0043-tui-viewer
- 2026-11-17 scope add crates/cli/src/tui — TUI panes, search, dashboard; key docs
- 2026-11-17 scope add crates/cli/tests/cli.rs — TUI panes, search, dashboard; key docs
- 2026-11-17 scope add references/config.md — TUI panes, search, dashboard; key docs
- 2026-11-20 set depends 0043-tui-viewer, 0048-tui-realm-refactor
- 2026-11-24 scope add src/tui — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope add tests/cli.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope add skills/specdev/references/config.md — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/src/tui — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/tests/cli.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm references/config.md — root package is the CLI (2026-11-24): crates/cli moved to the root

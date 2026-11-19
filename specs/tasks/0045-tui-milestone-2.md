---
id: 0045-tui-milestone-2
status: draft
scope: [crates/cli/src/tui, crates/cli/tests/cli.rs, references/config.md]
created: 2026-11-17
source: specs/ideas.md TUI simple interface; operator 2026-11-17; follow-ups recorded in 0043
depends: [0043-tui-viewer]
---
# Task: tui milestone 2

## Plan

- [ ] Search with `/`: across the browser's files, jump to a match in the view, next/previous match
- [ ] Task-state pane: status, stage, scope, open remarks, and recent log lines for the selected task or track, read through the existing task parser
- [ ] Dashboard view: open tasks and tracks with their current unit, open remarks count, ctx progress (the data `specdev status` already computes)
- [ ] Decide with the operator whether the TUI gets task actions (advance, approve) or stays a viewer that writes only remarks

^^^ pageUp / pageDown also, context dependent. Not sure about dashboard view. Certainly need to make better edit box (too small atm, need padding on right). Maybe we can integrate Jev somewhere near.
&&& Done outside this task: PageUp/PageDown page the files pane or the view, and the edit box is bigger with padding (plus `e` edits a `^^^` remark, and ←/→ now move between panes, with `[`/`]` for groups). Still open for discussion: the dashboard view and where Jev could fit.

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo test
- [ ] cargo clippy --all-targets -- -D warnings
- [ ] specdev check

## Manual checks

- [ ] Search, task-state pane, and dashboard tried in a live terminal — user: "…"

## Context

The ideas.md "TUI simple interface" entry became milestone 1 in 0043 (browser, block view, item mode, remarks). 0043 recorded the later work: search, a task-state pane, and dashboard views; its pane/widget split keeps them additive. Code lives in `crates/cli/src/tui/`. Scope and plan are a first cut for operator review.

## Log

- 2026-11-17 created: tui milestone 2
- 2026-11-17 set source specs/ideas.md TUI simple interface; operator 2026-11-17; follow-ups recorded in 0043
- 2026-11-17 set depends 0043-tui-viewer
- 2026-11-17 scope add crates/cli/src/tui — TUI panes, search, dashboard; key docs
- 2026-11-17 scope add crates/cli/tests/cli.rs — TUI panes, search, dashboard; key docs
- 2026-11-17 scope add references/config.md — TUI panes, search, dashboard; key docs

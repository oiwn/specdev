---
id: 0048-tui-realm-refactor
status: draft
scope: [crates/cli/src/tui, crates/cli/src/tui.rs, crates/cli/Cargo.toml, Cargo.lock, specs/overview.md]
created: 2026-11-20
source: operator 2026-11-20: use tui-realm for the TUI, refactor in a separate task
depends: [0043-tui-viewer]
---
# Task: tui realm refactor

## Plan

- [ ] Spike: one pane (the files browser) as a tui-realm component, to confirm tuirealm 4.1 on ratatui 0.30, the default features we need (crossterm backend only, no async, no derive unless it saves real code), and the release binary growth
- [ ] Module layout: `crates/cli/src/tui.rs` replaces `tui/mod.rs` (AGENTS.md: no `mod.rs`); one child module per component (files, view, composer, help, confirm) plus the application wiring
- [ ] Components: files pane, document view (block and item modes), comment composer, help popup, delete confirmation; each owns its state and keys, and focus moves through tui-realm's focus handling instead of the `focus`/`item_sel`/`confirm` fields on `App`
- [ ] Messages: key handling returns messages (open file, page, compose, edit, delete, confirm), and one update function applies them; disk writes stay in one place under the project lock
- [ ] Layout data: replace the render-writes-`Cell` pattern (page sizes, block tops) with state the components own, so key handlers stop reading values the last frame left behind
- [ ] Keep `doc.rs`, `browser.rs`, and `theme.rs` free of tui-realm: the document model, remark rules, and palette stay plain Rust with their unit tests
- [ ] Behaviour unchanged: every key, hint, notice, and the help text from 0043 and the direct fixes since; the existing render and key tests move over and pass
- [ ] `specs/overview.md`: Dependencies entry for `tuirealm` with the measured size, and the TUI module description

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo test
- [ ] cargo clippy --all-targets -- -D warnings
- [ ] specdev check

## Manual checks

- [ ] Live terminal: browse, page, enter and leave lists, comment, edit, delete with confirm, help, and reload on an external edit all behave as before — user: "…"

## Context

The TUI is about 3,500 lines on plain ratatui: `mod.rs` (1,183) holds state and every key handler, `render.rs` (1,079) draws and writes layout data back into `App` through `Cell` fields for the key handlers. 0045 adds search, a Dashboard screen toggled with Tab, and an action form, all of which are focus and modal work; the operator chose tui-realm (Elm-style components, messages, focus) as the base for that, and this refactor goes first.

- `tuirealm` 4.1.0 (2026-05-02) depends on `ratatui ^0.30`; the crossterm backend, tokio, serde, and derive are optional features. `tui-realm-stdlib` 4.1.0 has ready widgets; use it only where a widget fits as is.
- Text input stays `input.rs` here; `ratatui-textarea` is a separate research item on the roadmap.
- `overview.md` Dependencies needs the new crate justified, with the binary size measured like the ratatui entry (+289 KB).

## Summary

The TUI runs on tui-realm components with the same behaviour, `mod.rs` is gone, and 0045's new screens have a component model to land in.

## Log

- 2026-11-20 created: tui realm refactor
- 2026-11-20 scope add crates/cli/src/tui — the TUI moves onto tui-realm components
- 2026-11-20 scope add crates/cli/src/tui.rs — the TUI moves onto tui-realm components
- 2026-11-20 scope add crates/cli/Cargo.toml — the TUI moves onto tui-realm components
- 2026-11-20 scope add Cargo.lock — the TUI moves onto tui-realm components
- 2026-11-20 scope add specs/overview.md — the TUI moves onto tui-realm components
- 2026-11-20 set source operator 2026-11-20: use tui-realm for the TUI, refactor in a separate task
- 2026-11-20 set depends 0043-tui-viewer

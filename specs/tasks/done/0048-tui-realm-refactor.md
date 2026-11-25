---
id: 0048-tui-realm-refactor
status: done
scope: [Cargo.lock, specs/overview.md, src/tui, src/tui.rs, Cargo.toml]
created: 2026-11-20
source: operator 2026-11-20: use tui-realm for the TUI, refactor in a separate task
depends: [0043-tui-viewer]
---
# Task: tui realm refactor

## Plan

- [x] Spike: one pane (the files browser) as a tui-realm component, to confirm tuirealm 4.1 on ratatui 0.30, the default features we need (crossterm backend only, no async, no derive unless it saves real code), and the release binary growth
- [x] Module layout: `crates/cli/src/tui.rs` replaces `tui/mod.rs` (AGENTS.md: no `mod.rs`); one child module per component (files, view, composer, help, confirm) plus the application wiring
- [x] Components: files pane, document view (block and item modes), comment composer, help popup, delete confirmation; each owns its state and keys, and focus moves through tui-realm's focus handling instead of the `focus`/`item_sel`/`confirm` fields on `App`
- [x] Messages: key handling returns messages (open file, page, compose, edit, delete, confirm), and one update function applies them; disk writes stay in one place under the project lock
- [x] Layout data: replace the render-writes-`Cell` pattern (page sizes, block tops) with state the components own, so key handlers stop reading values the last frame left behind
- [x] Keep `doc.rs`, `browser.rs`, and `theme.rs` free of tui-realm: the document model, remark rules, and palette stay plain Rust with their unit tests
- [x] Behaviour unchanged: every key, hint, notice, and the help text from 0043 and the direct fixes since; the existing render and key tests move over and pass
- [x] `specs/overview.md`: Dependencies entry for `tuirealm` with the measured size, and the TUI module description

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo test
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check

## Manual checks

- [x] Live terminal: browse, page, enter and leave lists, comment, edit, delete with confirm, help, and reload on an external edit all behave as before — user (2026-11-24, after daily use and the blink fix): "close as \"done\" and do bookkeeping"

## Context

The TUI is about 3,500 lines on plain ratatui: `mod.rs` (1,183) holds state and every key handler, `render.rs` (1,079) draws and writes layout data back into `App` through `Cell` fields for the key handlers. 0045 adds search, a Dashboard screen toggled with Tab, and an action form, all of which are focus and modal work; the operator chose tui-realm (Elm-style components, messages, focus) as the base for that, and this refactor goes first.

- `tuirealm` 4.1.0 (2026-05-02) depends on `ratatui ^0.30`; the crossterm backend, tokio, serde, and derive are optional features. `tui-realm-stdlib` 4.1.0 has ready widgets; use it only where a widget fits as is.
- Text input stays `input.rs` here; `ratatui-textarea` is a separate research item on the roadmap.
- `overview.md` Dependencies needs the new crate justified, with the binary size measured like the ratatui entry (+289 KB).

## Summary

The TUI runs on tui-realm components with the same behaviour, `mod.rs` is gone, and 0045's new screens have a component model to land in.

## Findings

- **Shape:** `tui.rs` is the header plus `run`, `Pending`, `stamp`, `short`. `tui/app.rs` holds `Model`: it mounts the components, applies every `Msg` in `update`, and holds the only disk write (`write_doc`, under the project lock). The components are `files.rs`, `view.rs`, `composer.rs`, `help.rs`, `confirm.rs`. `render.rs` and the old `App` are gone. `doc.rs`, `browser.rs`, `input.rs` and `theme.rs` have no tui-realm.
- **Layout data:** `FilesPane` and `DocView` own their scroll, visible rows, and block tops, written by `view` and read by the page keys. The `Cell` write-back is gone.
- **Keys on the main thread:** `Application::init(EventListenerCfg::default())` starts no listener. The event loop and the tests share `Model::handle`; `to_event` keeps the key repeats that tui-realm's own conversion drops. Popups are mounted when opened and unmounted when closed, and get their content through attributes.
- **Binary:** +70 KB release (3,154,640 → 3,226,208 bytes, HEAD plus the other tasks' changes vs. the working tree). No derive, no async, no stdlib.
- **One change in behavior:** a kept draft reopens with the cursor at the end (accepted).
- **Kept as before, for a later task:**
  - Ctrl-C does nothing in the composer, and only closes the help;
  - the draft holds only one comment at a time;
  - a remark of 24+ characters is clipped in the confirm box;
  - a reload that cancels a comment ends on the reload notice;
  - targets are matched by source span only.
- `typos` rejects tui-realm's "umount" in prose; write "unmount".

## Test report

- **Behavior suite:** `tui/tests_behavior.rs`, 27 tests that use only `Harness`. 27/27 passed on the old `App`, and 27/27 pass on `Model` after the cut-over; only the `Harness` struct was rewired. 17 mutations of the old code each turned 1–7 tests red.
- **Components:** 25 new tests (composer 11, confirm 10, help 4) plus the coder's (`app` 15, `files` 10, `view` 20). After the cut-over: 354 unit + 65 `tests/cli.rs` pass; 28 tests of the old `App` and `render.rs` were removed, each with a counterpart.
- **Stand (pane `w3:p9`, new debug binary, scratch copy of `specs/`): 13/13 pass.** Covered: browse, groups, done fold, page (files and view), item mode, compose, Esc draft, edit, delete with confirm, help, quit confirm, Ctrl-C, and external edits (reload, new and removed files). `diff -ru` against the pre-walk copy was exact after every remark action.
- **Not covered:** held-key repeat, colors. `herdr pane send-keys` has no PageUp/PageDown names, so the walk sent xterm sequences through `send-text` instead.

## Review

- **Plan:** every Plan box matches the code. `tui.rs` replaces `tui/mod.rs`, there's one module per component (`files`, `view`, `composer`, `help`, `confirm`), `Model::update` is the single place that applies messages and writes, and `doc.rs`, `browser.rs`, and `theme.rs` stay free of tui-realm. I read `app.rs` closely while fixing the startup blink (release-bugs, 2026-11-24). The event loop, `tick`/`reload_doc`, and `handle` match the Findings.
- **Scope:** `src/tui*`, `Cargo.toml`, `Cargo.lock`, `specs/overview.md`. The paths moved from `crates/cli` to the root on 2026-11-24, and the scope was moved with them.
- **Since closing:**
  - the blink fix changed `event_loop`: it now uses a buffered terminal, a synchronized update, and draws only when dirty;
  - the open `&&&` follow-up bug is tracked in release-bugs and is being fixed on this code.
- **Verdict:** accept. The behavior suite carried over unchanged (27/27), the stand walk passed 13/13, and the operator has used it daily.

## Log

- 2026-11-20 created: tui realm refactor
- 2026-11-20 scope add crates/cli/src/tui — the TUI moves onto tui-realm components
- 2026-11-20 scope add crates/cli/src/tui.rs — the TUI moves onto tui-realm components
- 2026-11-20 scope add crates/cli/Cargo.toml — the TUI moves onto tui-realm components
- 2026-11-20 scope add Cargo.lock — the TUI moves onto tui-realm components
- 2026-11-20 scope add specs/overview.md — the TUI moves onto tui-realm components
- 2026-11-20 set source operator 2026-11-20: use tui-realm for the TUI, refactor in a separate task
- 2026-11-20 set depends 0043-tui-viewer
- 2026-11-24 scope add src/tui — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope add src/tui.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope add Cargo.toml — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/src/tui — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/src/tui.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/Cargo.toml — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 draft approved: close as "done" and do bookkeeping
- 2026-11-24 advance draft → ready
- 2026-11-24 scope approved: Cargo.lock, specs/overview.md, src/tui, src/tui.rs, Cargo.toml
- 2026-11-24 advance ready → in-progress/implement
- 2026-11-24 baseline: AGENTS.md@4c7ab6b3a025, skills/workspace/SKILL.md@e0bd30081f6c
- 2026-11-24 advance in-progress/implement → in-progress/verify
- 2026-11-24 advance in-progress/verify → in-progress/review
- 2026-11-24 advance in-progress/review → approval
- 2026-11-24 approved: close as "done" and do bookkeeping
- 2026-11-24 advance approval → done

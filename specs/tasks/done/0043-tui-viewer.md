---
id: 0043-tui-viewer
status: done
scope: [crates/cli/Cargo.toml, Cargo.lock, crates/cli/src/main.rs, crates/cli/src/tui, crates/cli/src/config.rs, crates/cli/tests/cli.rs, references/config.md, specs/overview.md, crates/cli/src/md.rs, crates/cli/src/fmt.rs]
created: 2026-11-17
source: specs/ideas.md TUI simple interface; operator session 2026-11-17
grade: huge
---
# Task: tui viewer

## Plan

- [x] Wire `ratatui = "0.30"` and a `tui` subcommand (text-only, like `init`/`skill`): terminal init/restore with panic-safe hook, empty shell renders
- [x] `tui/theme.rs` + `config.rs`: palette type, built-in defaults, `[tui.palette]` parsing (strict keys, named colors + `#rrggbb`, missing = default)
- [x] `tui/doc.rs`: view model from comrak via `md.rs` — blocks with source spans: frontmatter, headings, paragraphs, list/checkbox items, code blocks, `^^^` (open) and `&&&` (resolved) blocks
- [x] `tui/browser.rs` + `tui/mod.rs`: two-pane layout — grouped file browser (specs/, open tasks, tracks, done/ read-only) + document view; block-level navigation, scrolling
- [x] `tui/render.rs`: palette-driven rendering — bordered colored blocks for remarks/answers, dimmed frontmatter, selection highlight
- [x] Live reload: poll mtime + size on each event tick, re-parse the open file in place and refresh the browser list; keep the selection anchored to the same block (clamped if the file shrank); cancel the composer with a notice if its target span vanished
- [x] `tui/input.rs`: single-line composer, bottom-docked with the quoted target block above it; Enter/Esc; no newlines or lists by construction
- [x] Insertion + write-back: blank-line-padded `^^^ <text>` after the target block's last source line; positional insert for specs/tracks, `Task::parse` → body edit → `Task::render()` for task files; refuse on read-only targets (frontmatter, `## Log`, code blocks, remark lines, `done/`, `CHANGELOG.md`)
- [x] Tests + docs: view-model and insertion units (incl. `Task::render` round-trip), headless render smoke via ratatui `TestBackend`, palette config tests; `[tui]` in `references/config.md`, dependency note + ratatui-0.30 gotchas in `specs/overview.md`
  ^^^ testing, using tui
  &&& Received: inserted from the TUI as an item remark, indented under the item; `specdev scan` listed it as open (L22). Serves as the Manual check evidence.

## Acceptance

- [x] `cargo fmt --check && cargo build && cargo test && cargo clippy --all-targets -- -D warnings`
- [x] `specdev check`

## Findings

- Measured: release binary 2,282,576 → 2,654,208 bytes (+372 KB, +16.3%) with the first full viewer — close to the +289 KB stub estimate from planning; 2,687,392 bytes after the four operator review rounds.
- Block model lives in `md.rs` (`blocks()`, `DocBlock`, `Marker`) per the "all Markdown analysis through md.rs" rule; `fmt.rs`'s private `markdown_in` became `pub markdown_files` for the browser.
- Task-file insertion maps whole-file lines to body lines via the frontmatter line count (same arithmetic as `Task::parse`), edits only the body, and returns `Task::render()` output; a test pins frontmatter/Log byte-equality through the round trip.
- Keys: `Tab` panes, `↑↓/j/k` move, `←→/h/l` jump between groups in files (tracks · tasks · specs · done) and step into/out of a list in the view, `>`/`<` into/out of a list, `d` fold/unfold done, `Enter/g` focus view or comment, `c` comment block or item, `Esc` leave list/back/quit, `q` quit, `?` help. Moving the files cursor previews the file at once.
- Revision (operator, 2026-11-17): brighter defaults (light yellow/cyan/green); browser sections separated with blank rows and `── name` headers; `▸` pointer for the browser selection; the selected block gets a border (marker boxes recolor theirs) instead of a background; the composer is a centered modal whose Esc keeps the draft — `c` on the same block reopens it with the text intact (draft keyed by the target's source span, dropped when the block vanishes on reload).

## Manual checks

- [x] `specdev tui` in this repo: browse files, palette colors apply from `specdev.toml` — waived by user: "yes, skip the palette check for now" (browsing confirmed: "looks good finally")
- [x] Comment on a paragraph of a scratch spec, quit, `specdev scan` shows the remark open — agent: the operator's TUI-inserted `^^^ testing, using tui` (a Plan item of this task) showed as open in `specdev scan` at L22

## Context

- Operator remark (2026-11-17): agents edit spec files while the operator views them — the TUI is a live window, not a snapshot; dynamic reload is in scope (Plan step above).
- Operator decisions (2026-11-17): ratatui always-on (measured +289 KB, +12.6%, binary 2.28 → 2.57 MB on the repo release profile); this task is milestone 1 only — search (`/`), task-state pane, dashboard views are later tasks. The pane/widget split keeps them additive.
- `specdev scan`/`check` need no changes: inserted remarks are ordinary markers (`scan.rs` semantics — trimmed line start, outside code blocks, blank-line padded).
- Reuse `md.rs`/comrak; no second parser. Task-file writes only through `Task::render()`.

## Review

- All changed files are in scope (after adding `md.rs` and `fmt.rs` — touched before declaring them, a process miss caught here; each is the minimal home for what the TUI needed: `md::blocks()` and a pub'd `markdown_files`).
- Plan delivered as written: 9/9 steps, including the operator's live-reload requirement (mtime+size poll, span-anchored selection, composer cancellation when its target vanishes).
- Verified by tests: 216 unit + 58 e2e (7 new md/config/tui units + 2 headless `TestBackend` renders + 1 e2e text-only guard), full suite and clippy `-D warnings` clean, release binary +372 KB (within the approved always-on decision).
- Known limits, fine for milestone 1: no text wrapping in the view (house style is one line per paragraph; long lines clip), no search, `done/` files view-only, and the browser shows statuses but no task actions.

## Fix

Operator review (2026-11-17):

- [x] Colors are too bleak — brighter default palette
- [x] Left panel grouped as sections: 1) root files 2) tasks 3) tracks 4) done
- [x] Everything navigable by keys (incl. jumping between groups)
- [x] File opens immediately when the browser cursor moves — no Enter
- [x] Selection draws a border around the element instead of recoloring it
- [x] Comment text in a centered modal; Esc closes it but keeps the draft — reopening the same block preserves the text

Operator review 2 (2026-11-17): still pale, low contrast, cursor not visible.

- [x] Defaults switched from `light *` ANSI names (washed out under many terminal themes) to saturated `#rrggbb` truecolor; remark/answer/code/selection now distinct hues
- [x] Files cursor fixed: spacer rows shifted display rows away from `browser_sel`, so the list highlighted the wrong row; it now maps to the display row and draws a full-width solid bar (dark on the selection color) when focused, accent text when not — regression test `browser_bar_lands_on_the_selected_file`
- [x] Selected doc block: thick border in the selection color; `^^^`/`&&&` boxes are rounded, so they never read as the cursor
- [x] Focused pane: thick frame + bold title in `dialog`; unfocused: thin `border` frame

Operator review 3 (2026-11-17):

- [x] Files pane sized to its longest row, capped at a quarter of the screen (was a fixed 32%)
- [x] Group order tracks → tasks → specs → done (`Group` declares display order; entries stable-sorted by it)
- [x] `done` folded by default to a `── done (N) ▸ d` header; `d` toggles; the cursor stays on its file or falls back to the nearest one above
- [x] Comment modal: max 64 columns, 11 rows — up to 3 rows of wrapped quote, a rule, then a wrapping input area that scrolls with the cursor; hints moved to the bottom border
- [x] Item mode: `>` (or `→`) on a list block puts a cursor bar on single items, `↑↓` walk them (past either end leaves the list), `<`/`←`/`Esc` leave; `c` comments the item — inserted as an indented `^^^` continuation line right under the item (and after its existing remarks), so the list stays tight; scan counts it, fmt keeps it on its own line. `md::ListItemInfo` gained `end`, `indent`, and `markers`; item remarks render under their item

Operator review 4 (2026-11-17):

- [x] Item cursor is a thick border in the selection color around the item and its remarks (was a solid bar); in item mode the list itself gets a thin `border` frame so the pink one is the only cursor
- [x] Soft wraps: paragraphs, headings, frontmatter, marker boxes, and list items word-wrap to the pane with a hanging indent (past the checkbox/bullet or the marker); code blocks and tables still clip. Content always sits one column in from each side, so framing a block never reflows its text. The view is laid out on an offscreen canvas and windowed, which also clips a half-scrolled block cleanly; scroll is kept in `App` and moves only when the selection would leave the window
- [x] Hotkeys `r`/`t`/`s`: cursor to the first track/task/spec file, from either pane

## Summary

Interactive `specdev tui` viewer: a content-sized file browser (tracks, open tasks with status, specs, foldable read-only done archive; `r`/`t`/`s` jumps) with live preview, a soft-wrapping block view with saturated truecolor defaults and thick-border selection, item mode (`>`) for commenting single list items, and a compact wrapping comment modal whose drafts survive Esc; remarks insert through `Task::render`, and files live-reload as agents edit them.

## Log

- 2026-11-17 created: tui viewer
- 2026-11-17 set source specs/ideas.md TUI simple interface; operator session 2026-11-17
- 2026-11-17 set grade huge
- 2026-11-17 scope add crates/cli/Cargo.toml — ratatui dep + tui module + subcommand wiring, palette config parsing, docs; tests
- 2026-11-17 scope add Cargo.lock — ratatui dep + tui module + subcommand wiring, palette config parsing, docs; tests
- 2026-11-17 scope add crates/cli/src/main.rs — ratatui dep + tui module + subcommand wiring, palette config parsing, docs; tests
- 2026-11-17 scope add crates/cli/src/tui — ratatui dep + tui module + subcommand wiring, palette config parsing, docs; tests
- 2026-11-17 scope add crates/cli/src/config.rs — ratatui dep + tui module + subcommand wiring, palette config parsing, docs; tests
- 2026-11-17 scope add crates/cli/tests/cli.rs — ratatui dep + tui module + subcommand wiring, palette config parsing, docs; tests
- 2026-11-17 scope add references/config.md — ratatui dep + tui module + subcommand wiring, palette config parsing, docs; tests
- 2026-11-17 scope add specs/overview.md — ratatui dep + tui module + subcommand wiring, palette config parsing, docs; tests
- 2026-11-17 draft approved: Approved 0043-tui-viewer: interactive specdev tui viewer — grouped file browser, block-level navigation, palette from specdev.toml, bordered remark/answer blocks, single-line ^^^ insertion through Task::render, live reload of the open file as agents edit it; scope crates/cli/Cargo.toml, Cargo.lock, src/main.rs, src/tui, src/config.rs, tests/cli.rs, references/config.md, specs/overview.md.
- 2026-11-17 advance draft → ready
- 2026-11-17 scope approved: crates/cli/Cargo.toml, Cargo.lock, crates/cli/src/main.rs, crates/cli/src/tui, crates/cli/src/config.rs, crates/cli/tests/cli.rs, references/config.md, specs/overview.md
- 2026-11-17 advance ready → in-progress/implement
- 2026-11-17 scope add crates/cli/src/md.rs — block model belongs in md.rs per its 'all Markdown analysis' rule; fmt.rs markdown_in made pub as markdown_files for the browser file list
- 2026-11-17 scope add crates/cli/src/fmt.rs — block model belongs in md.rs per its 'all Markdown analysis' rule; fmt.rs markdown_in made pub as markdown_files for the browser file list
- 2026-11-17 advance in-progress/implement → in-progress/verify
- 2026-11-17 advance in-progress/verify → in-progress/review
- 2026-11-17 advance in-progress/review → approval
- 2026-11-17 advance approval → in-progress/fix (revision)
- 2026-11-17 advance in-progress/fix → in-progress/verify
- 2026-11-17 advance in-progress/verify → in-progress/review
- 2026-11-17 advance in-progress/review → approval
- 2026-11-17 approved: Accepted 0043-tui-viewer: interactive specdev tui viewer — tracks/tasks/specs/done browser with r/t/s jumps and a foldable archive, soft-wrapping block view with truecolor palette and thick-border selection, item mode for commenting single list items, wrapping comment modal with persistent drafts, remarks written through Task::render, live reload.
- 2026-11-17 advance approval → done

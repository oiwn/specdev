# specdev — overview

specdev is a small Rust CLI plus a bundled agent skill. The CLI scaffolds, inspects, and (for tasks) manages structured spec state; the skill teaches the spec workflow to any coding agent. This file overviews **developing specdev itself** — the workflow the skill teaches is documented in `skills/SKILL.md`, not here. Design: `specs/factory.md`. What's next: `specs/roadmap.md`.

Related work: Nguyen & Nguyen, *SDAD: Spec-Driven Agentic Development for the AI-Native SDLC* (arXiv:2608.20341, 2026) is independent academic work that reaches the same conclusions: discipline moves upstream into precise specs, explicit gates, verification separate from synthesis, and human sign-off. It is a position paper (illustrative numbers, no experiment), so cite it as related work, not as evidence. Ideas from it specdev doesn't have yet: verifier agents independent of the implementer (ideally another model family), and per-task provenance (spec revision, model, agent, gate outcomes).

## Core idea (operator, 2026-12-16)

1. **Specs and tracks live in the repo.** The operator writes specifications that describe how each part of the system should work. Tracks are large units of work, worked through unit by unit.
2. **The task is the core unit.** Tasks are not files in the repo: they are created and kept in the database (specdev-server), and agents and the operator change them through the CLI and the TUI.
3. **The task lifecycle:**
   1. **Draft.** An agent turns a note, an idea or other operator input into a task.
   2. **Review the plan.** The operator reads the draft and leaves `^^^` remarks; the agent answers with `&&&` and edits the task.
   3. **Approve the plan.** Once every remark is settled, the operator presses `a`. This is a gate: no open remark may be left. From then on, agents can pick up the task.
   4. **Build.** An agent implements the task, then verifies it.
   5. **Review.** The orchestrator reviews the work (to be defined in the orchestrator skill).
   6. **Approve the result.** The operator presses `a` again, or an agent approves the result when the operator asked it to.
   7. **Done.** The task is closed. A done task can later be deleted with `d`.

## Architecture

- `src/main.rs` — clap CLI: `init`, `scan`, `status`, `check`, `fmt`, `list`, `tui`, `skill`, `task`, `track`, with the `service` feature `service`, `stats`, `decide`, and with the `herdr` feature `ws`; global `--format text|json|toon`; crate-level `Error`.
- `src/md.rs` — the shared Markdown parser (comrak): headings, checkboxes, sections, code-block awareness, tables/diagrams, `fmt_facts`.
- `src/diag.rs` — `Diagnostic` (file, line, severity, code, message).
- `src/output.rs` — `Format` and the `Report` trait; renders commands as text, JSON, or TOON.
- `src/config.rs` — `specdev.toml` (task contract, pipeline, acceptance, scope, quality) with built-in defaults.
- `src/task.rs` — `Task`, `Status`, `Stage`; parse and `render()` (frontmatter + `## Log` regenerated, body byte-for-byte).
  - `src/task/id.rs` — `TaskId` (`0007-slug`).
  - `src/task/frontmatter.rs` — hand-written flat-YAML subset parser.
  - `src/task/log.rs` — `## Log` line format.
  - `src/task/store.rs` — `TaskStore`: loads `specs/tasks/` and `done/`, lookup, queue order, `_index.md`.
  - `src/task/transition.rs` — the legal status/stage moves (`is_legal`, `targets`, `next`) and `## Log` replay.
  - `src/task/cmd.rs` — `task new|list|show|index`.
  - `src/task/state.rs` — `task advance|block|set|scope`: frontmatter + `## Log` only, stage gates, and a before/after `check` safety net.
  - `src/task/done.rs` — `task done`: approval → done, archive to `done/`, CHANGELOG entry from `## Summary`, index.
  - `src/task/drop.rs` — `task drop`: any open status → dropped, archive to `done/`, no CHANGELOG.
- `src/check.rs` — `specdev check [--staged]`: task contract, log consistency, one active task, index freshness, scope vs changed files, quality gate, `unformatted`, plus the spec warnings from `status`. Errors exit 1.
- `src/track.rs` — tracks (`specs/tracks/*.md`, plain Markdown, no frontmatter): parse through `md`, `with_checkpoint` (the only write, `## Checkpoints` only), `track-section` diagnostics.
  - `src/track/cmd.rs` — `track new|list|show|checkpoint`; a day's checkpoints of one track share one CHANGELOG entry while it is the newest.
- `src/service.rs` — the server client commands: `service start|stop|status`, `decide`, and `presence` for `status`; `service/client.rs` is the std-only HTTP client.
- `src/ws.rs` — `specdev ws` (default `herdr` feature): the herdr workspace from `.ws.ron`. `ws/config.rs` (model, validation, pane labels and env per leaf), `ws/status.rs` (`.ws.ron` next to one `session.snapshot`), `ws/up.rs` (fresh build: layout per tab, typed commands, agents launched then settled, attach by `exec`), `ws/down.rs` (one `workspace.close`). herdr quirks (argv commands close their pane, `layout.apply` takes a tab or a workspace, socket `agent.start` returns while pending): `specs/herdr.md` Gotchas.
- `src/stats.rs` — `specdev stats [paths...]`: asks the server for raw per-fn metrics and flags hotspots against `[stats.rust]`; signal only.
- `src/vcs.rs` — changed files from the `git` CLI (read-only).
- `src/quality.rs` — `Metrics` per file (also behind `list --stats`) and the `[quality.*]` thresholds.
- `src/fmt.rs` — `specdev fmt`: soft-wrap paragraphs, `-` bullets, blank lines around headings, by position from `md::fmt_facts` (no re-render).
- `src/init.rs` — scaffolds `specs/`, `specdev.toml`, root `CHANGELOG.md`/`AGENTS.md` (AGENTS.md append-aware, idempotent).
- `src/scan.rs` — parses `^^^`/`&&&` markers.
- `src/tui.rs` + `tui/` — `specdev tui`: the interactive viewer, on tui-realm components.
  - `app.rs`: `Model`, which mounts the components, applies every `Msg`, and holds the only disk write.
  - Components:
    - `files.rs`: the files pane;
    - `view.rs`: the document view, with block and item modes;
    - `composer.rs`, `help.rs`, `confirm.rs`, `palette.rs` (Ctrl+P command palette), `picker.rs` (theme picker), the Statistics popup: the popups;
    - `stats.rs`: per-project statistics (specs via `list::stats_report`, tracks, stored tasks, activity).
  - Plain Rust, no tui-realm:
    - `doc.rs`: file → commentable blocks, remark insertion; task files go through `Task::render`;
    - `browser.rs`: the grouped file list;
    - `theme.rs`: effective palette → styles;
    - `themes.rs`: built-in themes from `themes/*.toml` (`include_str!`), layering (`[tui.palette]` > theme > `default`), the user's pick in `~/.specdev/tui.toml`;
    - `input.rs`: the one-line editor.
  - Behavior tests (`tests_behavior.rs`) drive `Model` headless through a `Harness`.
  - Reloads on an mtime+size poll and takes the project lock only per write.
- `src/status.rs` — health summary; `spec_diagnostics` (forbidden ctx content, archive nudge, missing root files) is shared with `check`.
- `src/list.rs` — `list` and `list --stats`.
- `src/skill.rs` — installs the bundled skills from `skills/<name>/`.
- `skills/specdev/SKILL.md` — the shipped skill; `skills/specdev/references/` — bundled examples, config, and CLI reference; `skills/<name>/SKILL.md` — the sub-skills. The layout matches the install.
- `crates/herdr` (`specdev-herdr`) — blocking client for herdr's Unix-socket API, protocol 22 (`specs/herdr.md`): socket resolution (`socket.rs`), one connection per request (`client.rs`), typed params and results (`types.rs`), `Error` keeping herdr's error code (`error.rs`), detached `herdr --session <name> server` start (`server.rs`). Live test: `cargo test -p specdev-herdr -- --ignored`.
- `crates/api` (`specdev-api`) — the CLI/server contract: v1 bodies and route paths (`v1.rs`), `~/.specdev` and socket paths plus root-relative path checks (`paths.rs`), trusted roots and project resolution (`trust.rs`).
- `crates/server` (`specdev-server`) — independently versioned service on a user-only Unix socket: `server.rs` (commands, env, socket bind/stale cleanup/shutdown), `http.rs` (axum routes, unversioned; error bodies), `worker.rs` (bounded queue, one decision thread), `store.rs` (the cache: plain in-memory maps per project), `code.rs` (syn stats engine, file walk, per-file cache by mtime + size), `decide.rs` (the `Decider` trait and its hosted Jev implementation on OpenRouter).
- `tests/cli.rs` — end-to-end binary tests.

## Build & test

`cargo fmt --check && cargo build && cargo test && cargo clippy --all-targets -- -D warnings`. `prek.toml` runs `cargo test --all-features` plus `specdev check --staged`, `typos`, `gitleaks` — so keep tests model-free (see the decide gotcha).

## Public surfaces

- `specdev` binary (via `cargo install`).
- Installable skill (`specdev skill install`) — global at `~/.agents/skills/specdev/`, or local at `.agents/skills/specdev/`.

## Task pipeline rules (as implemented)

- **Transitions** (`transition::is_legal`): draft ⇄ ready; ready → implement; implement → verify; verify → review | fix; review → fix | approval; fix → verify; approval → fix | done; blocked → draft | ready | any stage. Blocking is the `Blocked` log event, legal from any status but done/blocked/dropped. Dropping is the `Dropped` event, legal from any open status; `dropped` is terminal like `done`.
- **Replay**: `created` comes first and its title and date must match the file; `scope approved` only while ready and required before ready → in-progress; `ready → draft` drops the approval; scope add/rm count only after approval (draft scope is free); `set` events are informational (`source`/`depends` aren't compared). `draft approved` (`task approve`) is legal only in draft and cleared by re-entering draft; the gate itself is enforced by `advance`, not replay, so logs from before 0.4.0 stay valid.
- **`advance`** without `--to` takes the happy-path successor (draft → ready → implement → verify → review → approval; fix → verify); from approval and blocked `--to` is required. `--to` takes a status or a bare stage name.
- **Gates**: no open `^^^` and a recorded `task approve` for draft → ready; all Plan boxes ticked for implement → verify; all Acceptance boxes for verify → review; one active task (in-progress or approval). Entering fix past `max_attempts` blocks the task instead, exit 0 with a note.
- **Safety net**: every state command runs `check::task_diagnostics` before and after on a copy and refuses if the change adds errors (exact diagnostic match). Any `log-*` error beforehand refuses outright.
- **`set`**: empty value clears and logs `set <field> ""`; `depends` values resolve through `TaskStore::find`. Scope paths can't contain `, ` or ` — ` (log separators).
- **`task done`**: only from approval; refuses while `## Manual checks` has unticked boxes or `## Summary` is missing (first prose line becomes the CHANGELOG entry). Write order: archived file → remove old → CHANGELOG → index, computed and checked first; the entry goes above the newest dated `##` heading.
- **`task drop`**: closes tasks that won't be done, with a required `--reason`; no gates, no CHANGELOG entry, archived to `done/` with status `dropped`. Shares the archive write with `done` (`done::archive`).
- **Completeness** (`scope-empty`, `plan-empty`, `acceptance-empty`) is a warning in draft and blocked, an error otherwise. A missing `_index.md` is fine while there are no tasks.
- **Scope check**: only with exactly one active task. Exempt: anything under `specs/`, `[scope] always_allowed` globs; a plain entry covers its subtree. `--staged` → warnings; working tree → errors, unless `[task] explicit_only = true` (the default) — then warnings too, so small direct fixes don't force task creation (#19). No git → one `scope-skipped` warning. Changed files = `git diff HEAD` + untracked, so earlier commits of a multi-commit task aren't re-checked; before the first commit every file counts.
- **Quality gate**: kinds task (open task files), track (open tracks), ctx, overview, changelog; other `specs/*.md` get only the table rule. Defaults: task 150 lines / 8 plan steps / 6 scope, track 300, ctx 120, overview 200, changelog 400. Warnings unless `[quality] errors = true`. Omitted keys in a kind's table keep their defaults; `0` turns a limit off. Diagrams = plain/`text` code blocks with box-drawing characters or `+--`/`--+`; arrows alone don't count.
- **`fmt`**: joins a paragraph's lines (not across hard breaks or `^^^`/`&&&` lines; blockquotes untouched), `*`/`+` bullets → `-` (task items found from the parent `List`, since comrak emits `TaskItem`), one blank line around ATX headings except right after frontmatter. Covers Markdown under `specs/` (up to 3 folder levels; skips `tracks/`, legacy `tasks/`, hidden and `_` entries, symlinked dirs), open task files, and open tracks, the same set as the `unformatted` warning and `scan`.
- **Tracks** have no state machine: a file in `specs/tracks/` is open, `track checkpoint` gates nothing, and there is no scope check against a track. Design: `specs/tracks.md`.

## Dependencies

Keep the tree small; justify any addition in the change that adds it.

- `comrak` (defaults off) — Markdown AST with source positions; never used to re-render.
- `ron` 0.12 (`herdr` feature) — parses `.ws.ron`; with `specdev-herdr` measured +256 KB on the release binary (2.72 → 2.98 MB). Rejected: TOML/YAML (the file already exists in RON).
- `ratatui` 0.30 (+ its crossterm backend) — `specdev tui` only; measured +289 KB on the release binary (2.28 → 2.57 MB). Rejected: `cursive` (bigger tree, backend abstraction we don't need), hand-rolled crossterm rendering (the viewer's panes want widgets and layout), `notify`/`tui-textarea` (mtime polling and a one-line editor are smaller than any crate).
- `tuirealm` 4.1 (defaults off, `crossterm` only) — `specdev tui`'s components, messages, and focus. It's the base for 0045 (search, Dashboard, forms). Measured +70 KB on the release binary (3.15 → 3.23 MB, task 0048). No derive, no async, no `tui-realm-stdlib`.
- `serde` + `toml` (config), `serde_json` (JSON), `toon-format` (TOON, defaults off — its `cli` feature pulls clap, ratatui, syntect).
- `chrono` (`clock`, `std`) — local dates.
- `glob` 0.3 (zero deps) — scope matching with `require_literal_separator`; `globset` rejected (regex + aho-corasick).
- `clap`, `thiserror`. Frontmatter is a hand-written flat-YAML parser; no YAML crate.
- `syn` + `proc-macro2` (span-locations) (0014) — Rust AST parsing for code stats; server-only since 0.5; pure-Rust. Rejected: tree-sitter (C toolchain), rustc crates (unstable), hand lexer (fragile). syn's `printing` is on for `Spanned` (span lines).
- Git: the `git` CLI, read-only; no `git2`/`gix` (C build, large tree, can diverge from the user's git). Revisit only for bulk history access or no-git environments; then prefer `gix`.
- HTTP client and `dotenvy` (0056): server-only, to call hosted Jev and load keys from `.env`; `candle-*`, `tokenizers` and `hf-hub` were removed with local inference. `axum` (`http1`, `json`, `tokio`) and `tokio` serve HTTP + JSON on a Unix socket and bound the work; `rmcp` was dropped with MCP (0040). `tracing-subscriber` (`fmt`, `ansi`; no regex `env-filter`) prints server logs. The CLI has none of these; it shares only `specdev-api` (serde, serde_json, toml, thiserror, all already in its tree).
- `surrealdb` 4.0.1 (`protocol-ws`, `rustls`, plus `kv-surrealkv` behind the server's default `embedded` feature) — the server-owned task store. Embedded SurrealKV in `~/.specdev/db` is the default since 2026-12-15 so a new user needs no database setup; it costs a clean release build of 483 s against 62 s, 53 MB against 7.4 MB, 596 crates against 309 (`specs/research/embedded-store.md`), and the engine needs a 32 MiB tokio worker stack. `--no-default-features` keeps the remote-only server for a remote SurrealDB. Reintroduced 2026-11-25 after the 2026-11-11 removal cost 46 MB; the v4 remote client measured 4,140,192 → 7,308,400 bytes (+3,168,208 bytes, +3.02 MiB) and 20.13 → 42.76 s (+22.63 s) for a clean `server-release` build on macOS arm64. `ureq` uses rustls without its own provider so AWS-LC is selected once. The code-stats cache remains `std` maps.

## Gotchas / Knowledge

- The files under `skills/` are embedded via `include_str!` (`src/skill.rs`); the root package is the CLI, so they ship with it without symlinks; editing them changes the installed skill on reinstall. `skill check` compares versions, so without a version bump an updated bundle shows as "LOCALLY MODIFIED".
- `AGENTS.md` injection is the only append-aware path in `init`; all other files are write-if-missing.
- `init` and `skill` are still text-only; `--format json|toon` on them errors (`output::require_text`).
- `check::task_diagnostics` decides "archived" from the file's location, so the safety net checks `task done`'s moved file as archived.
- The git environment passes through unchanged so `--staged` inside a hook reads the hook's `GIT_INDEX_FILE`. E2e tests run every spawned command through `isolated()` (hook variables stripped, `GIT_CEILING_DIRECTORIES` set) and point `HOME` at a tempdir for skill tests.
- Test fixtures needing trailing spaces (Markdown hard breaks) use `concat!` with escapes — editors strip them from multi-line literals.
- comrak counts `1. [x]` as a task item (GFM); `md` counts only bullet-list task items.
- Workspace tests stay network-free: the decider is tested against a fake. Live Jev calls are manual checks only.
- Server logs ignore `RUST_LOG` so a shell-wide setting doesn't flood them; use `SPECDEV_SERVER_LOG`.
- macOS limits a socket path to 103 bytes; the server refuses longer paths with a hint to set `SPECDEV_SERVER_SOCKET`. The server's worker thread exits only after the router (the last `Inference` handle) drops, which `axum::serve` does on graceful shutdown.
- Code stats paths are relative to the `specdev-root` header's directory (the caller's cwd), not the project root; the cache key is the path relative to the canonical root. The server never reads `specdev.toml`: thresholds are applied in the CLI.
- `service start` can't be covered end to end from the CLI's tests (they can't name the server binary); they cover the failure paths through `SPECDEV_SERVER_BIN`, and the shutdown route is covered in `crates/server/tests/socket.rs`.
- Socket tests must not bind listeners in the test process: on macOS, close-on-exec is set after `socket()`, so a server spawned by a parallel test can inherit the listener. Make a stale socket by SIGKILLing a real server.
- Log diagnostics have no line numbers (`LogEntry` doesn't keep its source line).
- Task lookup accepts the full id, the sequence number (`1`, `0001`), or the slug. Broken task files are warnings, and their number stays reserved.
- `TaskId` and `Status` serialize as strings; TOON quotes ids that start with digits.
- This repo dogfoods its own `specs/` and `specdev.toml` (`forbid_tables = true`).
- ratatui 0.30 is split into `ratatui-core`/`ratatui-widgets`/`ratatui-crossterm` and moved `Borders`/stateful-list APIs versus the 0.2x docs most examples show; trust the crate's own docs. Render tests run headlessly on `TestBackend` (the component tests and `tui/tests_behavior.rs`), so no test needs a terminal.
- tui-realm: the app starts no listener thread (`EventListenerCfg::default()`). Keys go through `Model::handle` on the main thread, which the behavior tests share. tui-realm's own spelling `umount` fails the `typos` hook in prose, so write "unmount" there.
- The TUI never holds the project lock while running (agents must keep making state commands); it acquires it only around a remark write. Its live reload polls mtime+size every 250 ms — enough for spec-sized files, no watcher crate.

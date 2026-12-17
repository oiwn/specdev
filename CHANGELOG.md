# Changelog

Completed tasks, moved here from `specs/ctx.md` once every checkbox in their
plan is done. Newest entry at the top, dated. Freeform — one block per finished
task. This coexists with any conventional release notes already here.

<!-- Entry template:
## YYYY-MM-DD — <task title>

- what shipped
- files touched / decisions locked
-->

## 2026-12-17 — Symposium syncs each skill once

- A root `Symposium.toml` stops Symposium from reading this repo's `skills/` (the bundled skill source) as a workspace plugin, and keeps `.agents/skills` as the only source. Before, every skill was installed twice (hash-suffixed copies in `.agents/skills`, `.opencode/skills` and `.claude/skills`), and Symposium's copy replaced `.agents/skills/specdev`, which made `check` report the skill stale. Now each skill has one copy per harness, `references/` included.

## 2026-12-17 — service restart, and status says when the running server is older than its binary

- `specdev service restart` stops and starts the server in one command. `service status` and `service health` say when the running server is older than its binary on disk (reinstalled after it started) and name `specdev service restart`.

## 2026-12-17 — UI: status icons with an l legend, roguelike pitch, research above Features

- The TUI shows status icons, and `l` opens their legend. The website and specs carry the "roguelike" pitch, and "Related research" moved up the front page.

## 2026-12-17 — TUI layout: fixed left pane and a spec view with a line-number gutter

- The TUI's left pane has a fixed, configurable width. The spec view uses the freed space for a left gutter with line numbers, in one column.

## 2026-12-17 — ws down ends the crew gracefully and quits herdr; ws up rebuilds a restored session

- `specdev ws down`, typed in any pane (including one inside the session), stops each agent gracefully, then stops and deletes the project's herdr session, so the next `specdev ws up` builds a fresh crew.

## 2026-12-17 — TUI: show when a task was created, top left of the task view

- The TUI's task view shows when a stored task was created, top left, so its age is visible at a glance.

## 2026-12-17 — TUI: mail screen on Tab, watch every thread read-only

- Tab switches the TUI between the work screen (tasks, specs and tracks) and a mail screen. The mail screen lists every thread of the project on the left and the selected thread's messages on the right. It is watch-only: it marks nothing seen and changes no state.

## 2026-12-17 — TUI mail: send agent tui, show errors and mail stats

- The TUI identifies itself as the agent `tui`, so the server accepts its mail reads and the audit log shows them under that name. The mail screen shows errors and basic mail stats instead of a blank screen.

## 2026-12-16 — Parallel tasks: several in progress, owners, file graph for conflicts and next

- Let several tasks of one project be in progress at once: the limit is a setting (`[pipeline] max_in_progress`, 0 = unlimited, the default), and starting a task makes the actor its owner. Safety comes from a file graph in the store (task → files it plans to change): starting refuses when the task's files overlap an in-progress task's files unless a reason is given, and `specdev task conflicts` and `specdev task next` let the orchestrator see overlaps and pick tasks that can run side by side.
- Task `kql5`; source: specs/specdev-problems.md

## 2026-12-16 — Export one project by name

- `specdev service export --project <slug>` exports any one stored project by name, not only the caller's, so a whole project can be backed up from anywhere and restored with the existing `specdev service import`.
- Task `vwce`

## 2026-12-16 — Make the embedded SurrealKV store the server default, remote store behind --no-default-features

- Make the embedded SurrealKV store the default in specdev-server, behind a default cargo feature `embedded`, and keep a remote-only build for advanced users: `cargo install specdev-server --no-default-features` builds the small server that talks to a remote SurrealDB over the network.
- Task `2zgr`

## 2026-12-16 — Check SurrealDB embedded in specdev-server: build cost and whether it works

- Find out what it costs to run SurrealDB embedded inside specdev-server (`kv-surrealkv` only) instead of the remote SurrealDB server: build time, binary size, crate count, whether the current schema and queries work unchanged, and whether `surrealkit` migrations still apply. This is one candidate of `embedded-store-research` (Fjall is that task's baseline) and feeds its comparison.
- Task `yfb2`; source: specs/tracks/workflow.md

## 2026-12-15 — Approve with a, drop TUI task comments, show approval clearly

- In the TUI, `a` approves a stored draft after an informative confirmation, the TUI no longer writes task timeline comments (remarks go into the task with `c` as `^^^`), and an approved draft is visibly marked in the TUI list and header and in CLI `task show` and `task list`.
- Task `fsp5`; source: operator, 2026-12-14

## 2026-12-15 — Rename a project in the store after its folder is renamed

- Add `specdev project rename <old> [<new>]`: after a project folder is renamed, the user runs it in the new folder, confirms in the terminal, and the stored project with all its tasks and mail moves to the new slug in one transaction. The slug is always the folder name; `--slug` goes away.
- Task `p2bp`; source: operator, 2026-12-15

## 2026-12-15 — Website rework: homepage sections and a glowing 3D torus backdrop

- The website's homepage was reworked from the operator's review: a hero line about executable Markdown, a "Built with Rust" badge, Features with a task-store card, a full-width readable TUI demo, a Workflow list, crew layout sketches that name herdr, clearer install steps, and no Principles section. The flat polygon gave way to a glowing CSS 3D torus over a faint Voronoi texture with no parallax; TUI demo frames now line up like a real terminal; the Workflow page shows the pipeline as responsive blocks; docs code blocks fit without sideways scrolling.
- Task `scgu`; source: specs/website.md

## 2026-12-14 — Website: new pages, generated TUI demos, crew demo, ai-fancy look

- Website rebuilt from `specs/website.md`: a new Home, plus Workflow, TUI and Crew pages, with the docs restyled. The TUI demos are generated from the real TUI (`just site-frames` writes the frames from a test-only exporter) and played by a small vanilla-JS player. The Crew page has a scripted herdr demo. The new look adds a layered backdrop and a slowly morphing polygon figure. The Sass is split into partials, `check.rb` allows local scripts and checks the demo files, and `pages.yml` uses current actions. Also fixed the TUI timeline plural ("1 event") and a doubled save notice.
- Task `ifrt`; source: specs/website.md

## 2026-12-13 — Delete a done or dropped task from the TUI with d

- In the TUI files pane, `d` on a done or dropped task row (under the `done` fold) asks "delete <id> <slug>?" (y delete · n or Esc keeps it). `y` removes the task, its events and its links from the store, and the row disappears. TUI only for now; whether `specdev task delete` belongs in the CLI is an open question in `specs/ctx.md`.
- Task `656d`; source: specs/stories.md

## 2026-12-13 — Readable timeline: events say what changed, not a bare 'set'

- The stored-task timeline (TUI, and `specdev task log`) shows lines like `23:13 operator set:` that tell the operator nothing. Every body change (TUI remarks, ticks, the agent's `task edit` and `task tick`) is a whole-body `set` and the event only records `{"fields": ["body"]}`. Make each event say what happened, in words, about the part of the task it touched, and fold runs of the same thing.
- Task `uvbu`; source: operator 2026-12-13 (screenshot: a timeline of bare 'set:' lines)

## 2026-12-04 — Command palette (Ctrl+P) with Switch theme and Statistics

- Ctrl+P opens a command palette with substring search; its first two entries are "Switch theme" (the picker from krao) and "Statistics" (a per-project overview). `t` stops opening the theme picker and jumps to the Tasks group, as `r` jumps to Tracks and `s` to Specs.
- Task `4uhv`; source: specs/tui.md

## 2026-12-04 — Built-in TUI themes and a theme picker

- Ship four built-in color themes for `specdev tui`, one TOML file per theme in `themes/`, embedded in the binary with `include_str!`. Add a theme picker page in the TUI. The pick is saved per user in `~/.specdev/tui.toml`. `[tui.palette]` in `specdev.toml` still overrides single keys on top of the chosen theme.
- Task `krao`; source: specs/tui.md

## 2026-11-30 — release 0.5.2

- store moved to the Pi by export and import (9 ms per call); health and status name the store and the decider; TUI keeps a scroll margin and its cache heals after a store switch
- task slugs: optional slug per task, unique per project, required on task new, every task command takes an id or a slug; TUI list shows ● slug with a status-colored dot, open tasks grouped by status, done and dropped apart; the TUI no longer advances tasks
- Track `release-0-5-2`

## 2026-11-29 — release 0.5.2

- no API versioning (specdev_api::routes); specdev service export and import with a round-trip test and a cloud backup; TUI remark threads and instant writes with queued, rebased edits
- Track `release-0-5-2`

## 2026-11-28 — task store

- projects as records keyed by slug: project.surql, ProjectRepo with ensure on first use, /v1/projects routes, slug in the trust file, specdev init --slug and specdev project list/show/set
- task document and pipeline in the store: one Markdown body plus pipeline fields, shared transition table in specdev-api, server refuses illegal moves, a second in-progress task, ready without approval, and auto-blocks past the attempts cap; approve, scope and done-with-quote routes
- specdev task on the store: new/show/list/edit/tick/set/scope/approve/advance/block/drop/done/comment/link/log/brief with gates over the body, versioned writes, conflict refetch, CHANGELOG on done; the Markdown task subsystem and its config are removed; issue is a hidden alias
- check and scan on stored tasks: out-of-scope against the in-progress task's scope minus its baseline, ctx-task-inactive, remarks in stored bodies, one store-unreachable warning when down
- mail across projects: name@slug addresses stored qualified, threads live in the recipient's project, unknown slugs refused, orch reads its project's threads, thread task as a record link; reads retried like writes
- TUI stored tasks: dedicated view (header, status, body, timeline) and in-place editing through a background store worker (tick, remark, comment, gated advance), offline read-only
- skills and docs teach the store pipeline: specdev skill and references, crew, orchestrator (inbox at start, orch@slug), docs/server.md; valid_request_id limited to base32
- Track `task-store`

## 2026-11-25 — task store

- server connects to SurrealDB Cloud (v4, wss); specdev service health reports server and store; service cargo feature removed
- agent mailbox: specdev msg send/reply/show/thread/inbox --wait/close over threads in SurrealDB; schema in database/schema/mail.surql; tests on in-memory SurrealDB (dev-only)
- skills teach the mailbox: crew reads msg show and reports with msg reply; orchestrator dispatches graded packages as messages and waits on msg inbox --wait; AGENTS.md block tells workers not to load the specdev skill
- telemetry: one event envelope for CLI calls, server requests and mail writes in the call log (bodies as lengths); the server copies events into the schemaless event table; specdev events reindex; audit table dropped
- tasks in the store: task.surql (task, task_event, task_link), TaskRepo with versioned writes and task.* telemetry, /v1/tasks routes, specdev issue new/show/list/set/move/comment/link/log/brief; live scenario passed on the cloud
- Track `task-store`

## 2026-11-24 — release bugs

- server-backed e2e tests are gated on the service feature; cargo test --no-default-features passes
- Track `release-bugs`

## 2026-11-24 — release 0.5.2

- skill install --local and skill update add a marked exceptions block to .agents/.gitignore when git would ignore the installed specdev skills; skill-stale points at skill update
- Track `release-0-5-2`

## 2026-11-24 — release bugs

- tui: Enter or c on a ^^^/&&& block follows up on the block above, and the new remark lands after the last answer (confirmed live)
- Track `release-bugs`

## 2026-11-24 — release 0.5.2

- specdev skill update refreshes specdev's bundled skills in every installed scope and skips the rest; skill check hints it
- Track `release-0-5-2`

## 2026-11-24 — tui realm refactor

- The TUI runs on tui-realm components with the same behaviour, `mod.rs` is gone, and 0045's new screens have a component model to land in.
- Task `0048-tui-realm-refactor`; source: operator 2026-11-20: use tui-realm for the TUI, refactor in a separate task

## 2026-11-24 — release bugs

- tui draws each frame once, buffered and as a synchronized update, and only when something changed; no blink on first load (confirmed live)
- root package is the CLI; skill sources folded into skills/<name>/ as installed; no symlinks in the crate
- Track `release-bugs`

## 2026-11-22 — cloud jev

- specdev-server 0.3.0 asks hosted Jev on OpenRouter (`typesafe/jev-1.14`) instead of running TinyJev locally. The key comes from `.env` in the server's working directory, and without it `decide` returns `decider_unconfigured`. Each call's `usage.cost` is logged and totalled in status.
- Task `0056-cloud-jev`

## 2026-11-22 — release 0.5.2

- hosted Jev replaces local TinyJev in specdev-server 0.3.0 (no candle, key from .env, decider_unconfigured without it); docs and site updated; Release workflow publishes each crate in dependency order
- Track `release-0-5-2`

## 2026-11-22 — UI fixes

- skill check groups by scope with one colored line per skill; skill install reports installed, updated, or unchanged and leaves unchanged files alone
- Track `ui-fixes`

## 2026-11-22 — release bugs

- ws up retries agent.start while herdr reports agent_pane_busy (fish passes 3/3); an error during ws up starts on a fresh line
- Track `release-bugs`

## 2026-11-22 — agent context and tui quit

- Agent context reset decided and measured (orchestrator operator-managed; opencode workers fresh per task with `herdr agent prompt <name> "/new"`, `/compact` for long rounds), and `specdev tui` asks y/n before `q` or Esc quits, behind `[tui] confirm_quit`.
- Task `0053-agent-context-and-tui-quit`; source: operator 2026-11-22: agent context handling (specs/swarm.md, Context lifetime) + roadmap TUI quit confirmation

## 2026-11-22 — ws up progress

- `specdev ws up` shows its steps live on a terminal, with a counting wait line per settling agent; JSON, TOON, and piped output are unchanged.
- Task `0052-ws-up-progress`; source: specs/roadmap.md: ws up progress display (operator 2026-11-22)

## 2026-11-22 — ws up down

- `specdev ws up|down` build the herdr workspace from `.ws.ron` with the crew running, and tear it down; the repo moves off rmux.
- Task `0051-ws-up-down`; source: operator 2026-11-21: herdr build step 2, part 2 (specs/herdr.md)

## 2026-11-22 — ws config status

- `.ws.ron` model with validation, and `specdev ws status` comparing it with the live herdr session, behind the default `herdr` feature.
- Task `0050-ws-config-status`; source: operator 2026-11-21: herdr build step 2, part 1 (specs/herdr.md)

## 2026-11-22 — herdr client

- `crates/herdr` (`specdev-herdr`): a blocking Unix-socket client for herdr protocol 22 with typed calls, typed errors, and a detached server start.
- Task `0049-herdr-client`; source: operator 2026-11-21: herdr build step 1 (specs/herdr.md)

## 2026-11-19 — markdown for humans

- Readable specs: the skill now tells agents to format actively (bold key words, lead-in labels, inline code, italics, links, page structure, long-bullet spacing), and `specdev tui` now renders inline styles with the Markdown syntax hidden, numbered lists, nested items as their own rows, and blank lines between bullets.
- Task `0044-markdown-for-humans`; source: specs/ideas.md Rule to format markdown for humans; operator 2026-11-17

## 2026-11-17 — tui viewer

- Interactive `specdev tui` viewer: a content-sized file browser (tracks, open tasks with status, specs, foldable read-only done archive; `r`/`t`/`s` jumps) with live preview, a soft-wrapping block view with saturated truecolor defaults and thick-border selection, item mode (`>`) for commenting single list items, and a compact wrapping comment modal whose drafts survive Esc; remarks insert through `Task::render`, and files live-reload as agents edit them.
- Task `0043-tui-viewer`; source: specs/ideas.md TUI simple interface; operator session 2026-11-17

## 2026-11-11 — specdev service — server, code stats, TinyJev

- remove SurrealDB: the server cache is plain in-memory maps; release server binary 54.3 MB → 8.4 MB; status reports `cache` counts instead of `storage`
- track machinery: `specdev track new|list|show|checkpoint`; `check`, `fmt`, `scan`, and `status` cover `specs/tracks/`; new `[quality.track]` limits
- code stats on the server: `POST /v1/code/stats` parses Rust with syn and caches per file; `specdev stats` is now a service client (breaking: needs a running server) and no longer builds syn into the CLI
- service start and stop: `specdev service start|stop`, `POST /v1/shutdown`, a `Server:` line in `specdev status`; Metal is compiled in and the default on Apple Silicon (`decide-metal` feature removed)
- skill and docs: the skill teaches tracks and the friction log (`specs/specdev.md`); CLI reference, code-health and decide skills, docs, README, overview, and binaries match the 0.5 commands
- release 0.5 prepared: CLI 0.5.0 and specdev-server 0.2.0, all three crates pass `cargo publish --dry-run`, both binaries and the skills installed and checked end to end; publishing is the operator's step
- Track `specdev-service`

## 2026-11-11 — cli call log

- Call log: every `specdev` call and `specdev-server` request is appended to `~/.specdev/logs/calls-YYYY-MM.jsonl` with full arguments, `decide` input, exit code or status, error text, timing, and a shared session (`SPECDEV_SESSION`, else the project root); off with `SPECDEV_CALL_LOG=0` or `[log] calls = false`.
- Task `0042-cli-call-log`; source: Operator 2026-11-11: log every specdev call per session for later analysis of how agents use the skills

## 2026-11-11 — mcp project storage

- Add one in-memory SurrealDB cache to `specdev-server`, with rows keyed by project id.
- Task `0028-mcp-project-storage`; source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning

## 2026-11-11 — cli service client

- The CLI's default `service` feature talks to `specdev-server` over its Unix socket: `service status` and `decide`.
- Task `0041-cli-service-client`; source: User 2026-11-10: specdev CLI with a default feature proxies calls to the local service API over the Unix socket

## 2026-11-11 — remove mcp

- Replace MCP with HTTP + JSON over a user-only Unix socket and rename the service to `specdev-server`.
- Task `0040-remove-mcp`; source: User 2026-11-10: get rid of MCP; CLI talks to the service over the protocol chosen in 0039; rename the binary

## 2026-11-11 — service protocol research

- Chose HTTP + JSON over a user-only Unix socket (axum `specdev-server`, CLI as the only client), recorded the lifecycle and identity rules, and rewrote `specs/binaries.md` to that contract.
- Task `0039-service-protocol-research`; source: User 2026-11-10: drop MCP-first; specdev CLI calls a local service for heavy work (stats, SurrealDB cache, AST, call graph, TinyJev); research the protocol first

## 2026-11-10 — 0.4.0 — trust + papercuts (ctx task)

- Closed tasks 0001–0010 (0.4.0 batch + skill-stale), 0013–0018 (decide spike, Metal unlock, decide runtime, rust code stats), 0020 experimental skills, 0021 decide formats, and 0022 MCP/memory research; each has its own entry below.
- Moved to `specs/roadmap.md`: 0011 Nix flake and 0012 Homebrew tap (drafts, after release 0.5) and the parallel-tasks design (#21.5 + entity registry).
- Decisions kept: distribution before the parallel-tasks design (2026-10-27). Decision-model work is Rust-native, in-process Candle + TinyJev, never hosted (2026-10-31); since 2026-11-04 it runs in the separate server binary (`specs/binaries.md`).

## 2026-11-10 — mcp project identity

- Resolve the project for every MCP call from a client-config `X-Specdev-Root` header, serving only roots trusted through `specdev init`.
- Task `0035-mcp-project-identity`; source: User 2026-11-09: fully automatic project identity for MCP tool calls; no path argument per call; trusted folders like Codex

## 2026-11-09 — github pages website

- Add a polished Zola landing page and documentation site with reproducible builds and GitHub Pages deployment automation.
- Task `0031-github-pages-website`; source: User 2026-11-06: record the agreed Zola + Tailwind landing page and documentation plan as a draft for later

## 2026-11-05 — mcp server bootstrap

- Bootstrap the separate MCP binary with protocol/status support and shared, bounded local TinyJev inference.
- Task `0024-mcp-server-bootstrap`; source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning

## 2026-11-05 — slim cli binary

- Extract the independently versioned lightweight CLI into crates/cli, retaining offline behavior and excluding inference/service dependencies; delivered in the combined 0024 batch.
- Task `0023-slim-cli-binary`; source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning

## 2026-11-04 — mcp memory research

- Research CLI/MCP separation, storage, and memory; measure feasibility and specify follow-ups.
- Task `0022-mcp-memory-research`; source: User discussion 2026-11-03: shared Rust MCP, embedded SurrealDB, TinyJev, graphs/indexes, and agentic memory research

## 2026-11-04 — decide formats

- `specdev decide` honors `--format text|json|toon` — one compact text line per question, or the compact TOON form for agents — and both experimental skills now prefer TOON to save context.
- Task `0021-decide-formats`; source: session 2026-11-02: prefer toon for agent context; decide ignores --format today

## 2026-11-04 — experimental skills

- Two experimental agent skills — `decide` (local decision model at judgment points, every use logged) and `code-health` (stats-driven rules from each project's own evidence) — bundled into `specdev skill install`/`check` with an experiment loop built in.
- Task `0020-experimental-skills`; source: session 2026-11-01: experimental agent skills — decide usage discovery, code-health rules discovery

## 2026-11-04 — decide cli

- `specdev decide [--device cpu|metal]`: stdin JSON request in, answers with probabilities, top, and confidence out — the portable, feature-gated interface the decide skill (0020) calls.
- Task `0019-decide-cli`; source: session 2026-11-01: portable interface for the decide skill (0020)

## 2026-11-01 — rust code stats

- `specdev stats <paths...>`: per-fn cyclomatic complexity, nesting, and length from the Rust AST via syn, hotspot flags against `[stats.rust]` thresholds — a refactoring signal that always exits 0, with json/toon output for agents.
- Task `0014-rust-code-stats`; source: https://github.com/oiwn/specdev/issues/25

## 2026-11-01 — decide runtime

- Decide runtime promoted into the crate: `src/decide.rs` behind the opt-in `decide` feature with a golden-parity test (~7.5 s, release), fixtures and the uv regeneration env under `tests/fixtures/decide/`, spike example removed.
- Task `0018-decide-runtime`; source: session 2026-10-31: make decide production, move machinery into the codebase

## 2026-10-31 — decide metal unlock

- Metal GPU inference unlocked in-crate by one feature flag (`candle-nn/metal`): parity 15/15 at |dp| 0.0025, ~69 ms/case — MLX-class, no separate project needed.
- Task `0017-decide-metal-unlock`; source: session 2026-10-31: try candle+Metal unlock in-crate before a separate GPU project

## 2026-10-31 — local decision model spike

- Rust-native TinyJev-0.6B decisions proven in-crate: the candle port matches the MLX reference at worst |dp| 0.0012 (~0.5 s/case CPU release), behind an opt-in `decide` feature that leaves the default tree untouched.
- Task `0013-local-decision-model-spike`; source: https://github.com/oiwn/specdev/issues/24

## 2026-10-25 — skill stale

- `check` and `status` now warn `skill-stale` when the project's local skill install (`.agents/skills/specdev/`) drifts from the bundled skill — stale, modified, or missing files — with the `specdev skill install --local` remedy.
- Task `0010-skill-stale`; source: session 2026-10-25: silent skill/version drift until skill check is run manually

## 2026-10-25 — release 040

- Released 0.4.0: README synced with the batch, version bumped, skill reinstalled and verified current, #15–#20 closed and #21 updated.
- Task `0007-release-040`; source: https://github.com/oiwn/specdev/issues/21

## 2026-10-25 — Release 0.4.0: trust + papercuts

Batch of eight tasks from real-session friction (#15–#21), plus the 0.4.0 release itself. Human draft approval is now a recorded, gated step; tasks are explicit by default; task size grades make the quality gate honest for large working manuals; the skill ships a full config reference.

- `task approve <id> --note` — draft → ready requires the human's recorded approval; a bounce back to draft voids it (#17, #20).
- Explicit-only tasks — `[task] explicit_only = true` default; small fixes are direct edits; working-tree out-of-scope warns instead of erroring (#19).
- Task grades — `[quality.grade.<name>]` + `task set <id> grade`, `tiny`/`huge` defaults, split-or-raise warning wording (#18, #21).
- fmt hardening — paths restricted to `specs/` + open tasks; `fmt --check` for CI/hooks (#20, #21).
- `check` — ctx.md header invariant warning (#15); out-of-scope errors name the covering task (#20); `task done` CHANGELOG entries land above the newest dated heading (#20); `scope rm` takes a logged `--reason` (#20, #16).
- Skill — `references/config.md` (specdev.toml semantics) shipped and verified by a generalized installer/checker; docs cover `scope rm`, `task approve`, grades, explicit-only.
- Issues closed with the release: #15–#20; #21 stays open for the hygiene suite and parallel tasks.

## 2026-10-25 — config skill

- The skill ships `references/config.md` (full `specdev.toml` semantics, rules, recipes, sizing philosophy), and the installer/checker now ship and verify every bundled reference file, not just examples.
- Task `0009-config-skill`; source: https://github.com/oiwn/specdev/issues/21

## 2026-10-25 — task grades

- Tasks declare a size grade (`task set <id> grade <name>`, from `[quality.grade.<name>]` tables; default `tiny`/`huge`), the quality gate measures against it, and over-limit warnings say whether to split or raise the grade.
- Task `0008-task-grades`; source: https://github.com/oiwn/specdev/issues/18

## 2026-10-25 — explicit only

- Tasks are explicit by default: the skill says never create a task unless asked, and working-tree `out-of-scope` is a warning unless a project sets `[task] explicit_only = false`.
- Task `0006-explicit-only`; source: https://github.com/oiwn/specdev/issues/19

## 2026-10-25 — task approve

- `specdev task approve <id> --note "<their words>"` records the human's draft approval in the log, and `advance` refuses draft → ready without it.
- Task `0005-task-approve`; source: https://github.com/oiwn/specdev/issues/17

## 2026-10-25 — scope ergonomics

- `task scope rm` accepts an optional logged `--reason`, and out-of-scope errors name the other open task whose scope already covers the file.
- Task `0004-scope-ergonomics`; source: https://github.com/oiwn/specdev/issues/20

## 2026-10-25 — changelog placement

- `task done` CHANGELOG entries now land above the newest dated entry instead of above whatever level-2 heading comes first.
- Task `0003-changelog-placement`; source: https://github.com/oiwn/specdev/issues/20

## 2026-10-25 — ctx header invariant

- `check` and `status` now warn `ctx-header` when `ctx.md` doesn't start with `# Current Task Context` (optionally `: <task>`), with the offending line number.
- Task `0002-ctx-header-invariant`; source: https://github.com/oiwn/specdev/issues/15

## 2026-10-25 — fmt hardening

- `specdev fmt` refuses paths outside `specs/` and open task files, and gains `--check` (report-only, exit 1) for CI and hooks.
- Task `0001-fmt-hardening`; source: https://github.com/oiwn/specdev/issues/20

## 2026-10-05 — New specdev version: Phases 6–7

Closes the ctx.md task "New specdev version and updated workflow" (started 2026-10-02). Phase 8 — skill, docs, dogfood, 0.3.0 release — moved to `specs/roadmap.md` → Next. Durable rules and gotchas from its Findings now live in `specs/overview.md`.

- **Phase 6 — `task done`** (`src/task/done.rs`): approval → done, file moved to `specs/tasks/done/`, a dated CHANGELOG entry built from the task's one-line `## Summary`, index regenerated. Refuses without a Summary or while `## Manual checks` has unticked boxes; everything is checked before the first write. `check` adds `summary-missing` (warning, approval tasks) and `not-archived` (error). `state.rs` split its load/guard, log-append, and safety-net steps into shared helpers.
- **Phase 7a — quality gate** (`src/quality.rs`): per-file `Metrics` (also behind `list --stats`, which gained `lines`/`code`/`tbl` columns) and `[quality.*]` thresholds per kind — task 150 lines / 8 plan steps / 6 scope, ctx 120, overview 200, CHANGELOG 400. Warnings by default, errors with `[quality] errors = true` (then the state commands' safety net also refuses, e.g. a `scope add` past `max_scope`). `forbid_tables` flags Markdown tables and ASCII box diagrams. Omitted keys in a kind's table keep their defaults; `0` turns a limit off.
- **Phase 7b — `specdev fmt`** (`src/fmt.rs`): unwraps hard-wrapped paragraphs (not across hard breaks or `^^^`/`&&&` lines), `*`/`+` bullets → `-`, blank lines around `#` headings — by position from `md::fmt_facts`, every other byte kept. Covers `specs/*.md` and open task files; `check` warns `unformatted` on the same set. `init`'s templates are soft-wrapped now, and this repo's specs were reformatted with it.
- This repo got its own `specdev.toml` (`forbid_tables = true`). 156 unit + 38 e2e tests; clippy `-D warnings` clean; `prek` passes.

## 2026-10-04 — New specdev version: Phases 3–5

Part of the ongoing task "New specdev version and updated workflow" (Phases 6–8 remain in `specs/ctx.md`).

- **E2e coverage first**: `tests/cli.rs` gained `task index`, `skill install`/`skill check` (with `HOME` pointed at a tempdir), and behavioral `scan`/`status` tests, so the Phase 3 refactor had a net.
- **Phase 3 — `specdev check`** (`src/check.rs`, `src/task/transition.rs`): one transition table plus a `## Log` replay; per-task contract (id/filename, `stage`/`blocked_reason` iff, required sections, `depends`, completeness — warnings in draft, errors after), scope lint, log consistency (frontmatter must equal the replayed state), one active task, `_index.md` freshness, ctx warnings folded in from `status`. Errors exit 1. `scan` and `status` now emit reports, so `--format json|toon` works on them; `status` warnings read `<file>: <message>`.
- **Phase 4 — state commands** (`src/task/state.rs`): `task advance [--to]`, `task block --reason`, `task set`, `task scope add|rm`. Gates: no open `^^^` for draft → ready, Plan ticked for implement → verify, Acceptance ticked for verify → review, one active task; entering fix past `max_attempts` blocks the task. Every command refuses a change that would add `check` errors and refuses outright on a broken log.
- **Phase 5 — scope check** (`src/vcs.rs`): `check` compares changed files from the `git` CLI (read-only) with the active task's scope; `specs/` and `[scope] always_allowed` are exempt, plain entries cover their subtree. `check --staged` warns and runs as a `prek.toml` hook. No git → one `scope-skipped` warning. `task new` pre-fills `## Acceptance` from `acceptance.default`; `Manual checks` joined the default optional sections.
- Fixed: a freshly initialized project failed `check` on the missing `_index.md`; a missing index is now fine until the first task exists.
- Dependencies: `glob` 0.3 (+1 crate, no deps of its own). 135 unit + 34 e2e tests; clippy `-D warnings` clean.

## 2026-10-03 — New specdev version: design + Phases 1–2

Part of the ongoing task "New specdev version and updated workflow" (Phases 3–8 remain in `specs/ctx.md`).

- **Design ("Dark Factory")** in `specs/factory.md`: a multi-stage pipeline per task (draft → ready → implement → verify → review → fix → approval → done), one active task with a queue, a `scope` file contract approved at `draft → ready`, a per-task `## Log` so state is validated without git history, the task contract defined in `specdev.toml`, hardcoded `Status`/`Stage` enums. specdev is an agent-agnostic tool, not an orchestrator; it never writes to git and reads it only via the `git` CLI.
- **Specs aligned**: roadmap milestones mapped to the phases, overview states the new direction, skill formatting rule switched to soft wraps (plus the practical moshack additions: edit-scope boundary, archival-gate wording, remark/prose consistency, compression boundary).
- **`AGENTS.md`** rewritten with design principles, Rust conventions (no `mod.rs`), spec-writing rules, gotchas, and the full verification command; `_typos.toml` added.
- **Phase 1 — foundation**: `src/md.rs` (comrak outline; `list`/`status`/`scan` no longer count headings, checkboxes, or `^^^` inside code blocks), `src/output.rs` (global `--format text|json|toon`), `src/config.rs` (`specdev.toml` with defaults), `src/diag.rs`, `src/task.rs` + `src/task/{id,frontmatter,log}.rs` (hand-written flat-YAML frontmatter, log grammar, body kept byte-for-byte).
- **Phase 2 — commands**: `init` also writes `specdev.toml` and `specs/tasks/done/`; `task new|list|show|index`; generated `specs/tasks/_index.md`.
- Fixed: `list --stats` `[ ]` column printed the total checkbox count instead of unchecked.
- Dependencies: runtime tree 23 → 53 crates (comrak, serde, toml, serde_json, toon-format, chrono). 109 unit + 15 e2e tests; clippy `-D warnings` clean.

## 2026-07-15 — `specdev list` + `list --stats` command

- New `specdev list` command: lists `specs/*.md` with the first Markdown header
  as the description and a line count.
- `specdev list --stats` adds a structural breakdown per file: heading counts by
  level (H1/H2/H3/H4+), checkboxes ([x]/[ ]), open `^^^` remarks, and word count.
- Core files list in canonical order (overview, ctx, roadmap, ideas, cleanup),
  then extras alphabetically.
- ctx.md H1 is now `# Current Task Context: <task>` — the header doubles as the
  `list` description. The no-task state is header-only, not blank.
- New `src/list.rs` module with `first_header`/`count_headings`/`truncate`
  helpers (unit-tested); `init` ctx template updated to header-only.
- Header ripple across SKILL.md, AGENTS.md (root + init template), README,
  overview. 45 tests pass; clippy clean.

## 2026-07-15 — specdev time-axis redesign + content routing

- Established the **time-axis content-routing model**: `CHANGELOG.md` (root) ←
  `specs/ctx.md` → `specs/roadmap.md` → `specs/ideas.md`; `overview.md` holds
  Gotchas/Knowledge; `cleanup.md` is read-on-demand.
- `ctx.md` is now a **narrow checkbox plan** (Task / State / Plan / Context /
  Next) with a forbidden-content norm. Agents tick boxes while implementing.
- **Definition of done**: all `[x]` → archive to `CHANGELOG.md`, reset ctx.
  Archival is agent-driven on user request; no destructive CLI command, by
  design.
- Added `AGENTS.md` (root) so third-party agents are aware of specdev.
- `init` now scaffolds `roadmap.md` + root `CHANGELOG.md`/`AGENTS.md`.
- `status` reports task progress (`N/M` steps), flags forbidden content in
  ctx, nudges archival when all steps are checked, and warns on missing root
  files.
- Rewrote `skills/SKILL.md` with the routing table + soft template; added a
  before/after routing example to `references/examples.md`.
- 35 tests pass; `cargo clippy -D warnings` clean.

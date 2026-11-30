# Track: task store

## Goal

Tasks move from Markdown files into SurrealDB, so state changes never rewrite a file an agent is editing, agents read only the fields they need, and the crew gets mailboxes. This track builds the base (connection, task layout, repository, mailbox, telemetry, TUI) and then keeps growing on top of it. Direction and evidence: `specs/specdev-problems.md`.

## State

Units 1–14 landed (2026-11-25 to 2026-11-28; details in `CHANGELOG.md` and git):
- **Store:** specdev-server connects to SurrealDB Cloud (v4) over `wss` (`crates/server/src/database.rs`), `SURREALDB_*` from `.env` or `~/.specdev/.env`. Writes are serialized and retried; reads retry the same transient errors without the write semaphore. The retry walks the whole error chain (the cloud wraps `Transaction not found`).
- **Schema** in `database/schema/`: `project.surql`, `task.surql`, `mail.surql`, `event.surql`, SurrealKit's `setup.surql`. **Not yet synced to the cloud** since the batch (see Units, 15).
- **Projects** are records keyed by slug (`project` table, `ProjectRepo`, `/projects`). The trust file maps a checkout to a slug (`slug = "…"`, else derived from the folder name); the server creates the record on first use. `specdev init --slug`, `specdev project list | show | set`.
- **Tasks** live only in the store: one Markdown `body` plus fields (status, stage, kind, priority, risk, grade, labels, assignee, scope, approval, approved scope, baseline, attempts, blocked reason, version). `specdev task new | show | list | edit | tick | set | scope | approve | advance [--to] | block | drop | done | comment | link | log | brief`; `issue` is a hidden alias for one release. Gates run in the CLI over the body (`src/gate.rs`); the server enforces legal moves (`crates/api/src/pipeline.rs`), one in-progress task per project, approval before ready, the attempts cap (auto-block), reasons and versions. `done` writes the CHANGELOG entry after the server accepts.
- **The Markdown task subsystem is gone** (`src/task/*` file store, `_index.md`, archive, log replay, their check rules). Removed config: `[task] extra_fields`, `explicit_only`, `[quality.task]`, `[quality.grade.*]`; a stored task's `grade` is free text without limits.
- **check and scan on the store:** `out-of-scope` against the in-progress stored task's scope minus its baseline, `ctx-task-inactive`, open `^^^` in open task bodies; one `store-unreachable` warning when the server or store is down.
- **Mail:** addresses `name@slug` (bare means the caller's project), stored qualified; a thread lives in the recipient's project; unknown slugs refused; the project's `orch` reads every thread of its project. Workers report done and stuck to `orch`.
- **TUI:** a dedicated stored-task view (`src/tui/stored.rs`: header, status line, body through the doc renderer, timeline) and in-place editing through a background store worker (`src/tui/store_worker.rs`): `Space` tick, `c` remark, `a` comment, `m` advance with a confirm; footer shows saving, refusals and stale; offline is read-only.
- **Telemetry:** one event envelope (`crates/api/src/event.rs`) in `~/.specdev/logs/calls-YYYY-MM.jsonl`, copied into the schemaless `event` table; `specdev events reindex` rebuilds it. `task.approve | scope | done` kinds added.
- **Skills and docs** teach the store pipeline: `skills/specdev/SKILL.md` and references, crew, orchestrator (reads `msg inbox` at start, writes `orch@<slug>` across projects), `docs/server.md`.
- **Tests** run on `mem://` with the real schema (dev-only `kv-mem`): 410 unit + 82 CLI in the root package, 146 + 18 in the server, 47 in the api.
- **Open nits:** `REINDEX`/`Reindex` duplicated in server and CLI; `specdev-api` needs a version bump; reindex makes about one round trip per line; `specs/overview.md` is over its word limit and still describes task files; the `AGENTS.md` block from `specdev init` still mentions task files; the live-trial data (`czax`, `hmsz`, old threads under hashed project ids) is still in the cloud.

## Decisions

- **For the operator first.** Hardcoded layout and enums, one operator, no general-purpose configuration. Generalize later from use.
- **Specs are files, tasks are not** (operator 2026-11-26). Specs and tracks stay in git; tasks live only in the store, with no task files of any kind. **Start fresh** (2026-11-28): nothing imported; the operator deletes `specs/tasks/` himself.
- **One Markdown body per task** (operator 2026-11-28). Gates run in the CLI over the fetched body; the server enforces what needs no Markdown. A write names the version it read, so a gate checked on version N can't land on a changed body.
- **specdev-server owns the store.** The CLI and TUI reach it only through the socket API; store commands need a running server. One repository per area (`TaskRepo`, `MailRepo`, `ProjectRepo`) with a closed set of operations; nothing else builds SurrealQL.
- **Projects are records, keyed by slug** (operator 2026-11-28). The old id was a hash of the checkout path, so a moved checkout became a new project.
- **Remote only, no embedded engine** (operator 2026-11-25). `surrealdb` 4.x over `protocol-ws`; tests on `mem://` with `kv-mem` in dev-dependencies only, no hand-written fakes for the store.
- **Build on the cloud, then switch to the Pi.** The operator's Raspberry Pi runs SurrealDB; the switch only changes `SURREALDB_HOST`. Each machine keeps its own specdev-server; the database is the shared point.
- **ZeroClaw is postponed** (operator 2026-11-28) until the operator has used it for real.
- **Schema as `.surql` in `database/schema/`,** applied with `surrealkit sync`; the server never changes the schema. Connection settings use SurrealKit's `SURREALDB_*` names.
- **Agent identity is a name, not a record** (`--as` or `SPECDEV_AGENT`, `[a-z0-9-]{1,32}`, `orch` is the orchestrator); coordination, not security.
- **Small graded packages, run in parallel by crate** (operator 2026-11-25). S: one module, known pattern; M: two or three modules or one new concept; L: never dispatched, split first. Each report ends with turns, tokens and minutes. Code is written by the opencode workers; the orchestrator plans, prompts, reviews and runs the full checks.
- **Telemetry is for finding bottlenecks,** never read to decide behaviour; JSONL files are the source, the `event` table a droppable copy; bodies logged as lengths.

## Units

### 15. Switch to the Pi (next)

Goal: the store runs on the operator's Raspberry Pi.

- **Operator first, on the cloud (to try the batch live):** wipe the old `task`, `task_event`, `task_link`, `thread`, `message`, `cursor` rows (start fresh; old rows would fail the changed field checks), run `surrealkit sync`, delete `specs/tasks/`, run `specdev skill update` for the local skills.
- **Agent:** the live scenario: project record, a task from new to done through every gate, a stale-version conflict, cross-project mail, an edit in the TUI.
- **Then the Pi:** stored task `5ozm` (export and import first, then the move; draft, 2026-11-29).
- 2026-11-29: the cloud schema is synced and stored tasks are in real use (halalyx). The TUI issues found are in `specs/tracks/ui-fixes.md`.

### Open for the operator

- **Grade limits** for stored tasks: bring back `[quality.grade.*]` (plan size, scope size) or leave `grade` as a free label?
- **A simplify pass** before commit: the batch added about 15.5 k lines and removed 6.8 k. One reduction-only package (no behaviour change) on the largest new modules (`crates/server/src/task/surreal.rs`, `src/task.rs`, `src/task/pipeline.rs`, `src/tui/app.rs`), guided by `specdev stats`.
- Whether the mailbox stays beyond done and stuck reports and cross-project notes.

### Later (no plans yet)

- `task digest` for the orchestrator (and later for an operator's assistant such as ZeroClaw).
- Orchestrator dispatch tools: split a task into sub-tasks with briefs, list free workers, wait once for all running packages.
- A built-in text editor in the TUI for the body (`$EDITOR` would need a file); live queries for push updates.
- Agent memory (facts with kind, labels, source, superseded); areas as labels mapped to code paths.
- An embedded on-disk store (`kv-surrealkv`), with the server applying the schema through the SurrealKit library.

## Pipeline simplification (to think about)

Operator, 2026-11-30: "I think this is a shitshow, we should prevent agents from doing that. Maybe think how to simplify the system?"

- **The case:** halalyx's orch worked pypl from 01:03 to 01:26, then wrote the bookkeeping in one Python script: 8 Plan ticks, advance, 4 Acceptance ticks, advance, a Review, advance: 15 writes in a second. Whether any Acceptance command ran can't be told from the store.
- **Why the design invites it:** the ritual costs one write per checkbox and one call per stage, so a capable agent scripts it; and the gates check form ("all boxes ticked", "`## Review` not empty"), not substance, so faking them is free.
- **Proposal:**
  - fewer states: draft, ready, active, review, done, plus blocked and dropped; no implement/verify/review/fix stages, no attempts counter;
  - Plan boxes become the agent's notes, tickable but gating nothing;
  - one evidence call, `specdev task submit <id> --summary "…" --check "<command>: pass" …`, moves active → review in one write and stores one report event with what specdev can check itself: the files changed since the task started (read from git), changes outside scope, and the agent's stated result for every Acceptance item; it refuses when nothing in scope changed or an Acceptance item has no result;
  - review is the operator's: read that report in the TUI, confirm the acceptance string, the agent records it with `task done`; no agent-written `## Review` gate (the TUI's `m` goes away too).
- **Open: should `submit` run the Acceptance commands itself** and store exit codes and output tails? Only that makes the evidence real, and it breaks the principle that specdev never runs project commands (`AGENTS.md`). Orch's lean: start without it; add it if stated results turn out false.
- It changes the task schema (stages, attempts), so it lands in the same sync as the rest of the release track's schema pass (record links, store-enforced rules).

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --no-default-features
- [x] cargo test --workspace
- [x] cargo test --no-default-features
- [x] cargo clippy --all-targets --all-features -- -D warnings
- [x] specdev check
- [x] specdev service health (server up, store connected)

## Learned

- `surrealdb` 4 pulls AWS-LC into rustls while `ureq` pulls ring; give the HTTP client `rustls-no-provider` so one provider is left.
- `cargo test` at the root covers only the CLI package; the server's tests need `cargo test --workspace`.
- **SurrealDB 4 refuses to make a table that already has rows SCHEMAFULL** without a migration clause; tables a background writer may create first (`event`, `event_offset`) are schemaless.
- **SurrealDB's engine overflows the default 2 MiB test-thread stack** in debug builds; scenario tests run on 32 MiB (`testkit.rs`).
- **SurrealDB Cloud (free tier) refuses concurrent writes** on one connection (`isolate_memory`, transaction conflicts, `Transaction not found`), and wraps some of these errors in others; the server serializes writes and retries on the whole error chain.
- **clap reads a value starting with `-` as a flag:** free-text options need `allow_hyphen_values`.
- **The installed binaries go stale** while a track changes commands or routes; the orchestrator reinstalls both (`cargo install --path crates/server`, `cargo install --path .`) after server or CLI changes. Changing the project identity hid mail filed under the old ids.
- **herdr drops a pane's name** on the first prompt after `/new`; check `herdr agent list` after each reset.
- **Parallel packages collide on the build, not only on files.** Different crates work (server against CLI, units 5–7 and C/D in units 8–14). Two packages in the root crate at once (T1 and T2a) each stopped on the other's broken build while their own files also failed; one follow-up prompt each fixed it. Docs packages run fine beside code.
- **Calibration, units 8–14** (16 packages, two opencode workers on a free model): S packages 7–15 min; M packages 7–45 min, most 15–30; 15–300 k tokens per package. Every grade held. One M package (D1) lost 40 min to a hung model request: the pane showed no change, its files no edits; `esc` and a "finish and report" prompt resumed it with its context. Workers asked once to widen scope (an api file) instead of editing it: the stuck path works.
- **Mailbox reports need a fallback:** two reports failed on the cloud's `Transaction not found` before the retry fix; briefs now ask for the report as the final answer too, read from the pane.

## Checkpoints

- 2026-11-28 — skills and docs teach the store pipeline: specdev skill and references, crew, orchestrator (inbox at start, orch@slug), docs/server.md; valid_request_id limited to base32
- 2026-11-28 — TUI stored tasks: dedicated view (header, status, body, timeline) and in-place editing through a background store worker (tick, remark, comment, gated advance), offline read-only
- 2026-11-28 — mail across projects: name@slug addresses stored qualified, threads live in the recipient's project, unknown slugs refused, orch reads its project's threads, thread task as a record link; reads retried like writes
- 2026-11-28 — check and scan on stored tasks: out-of-scope against the in-progress task's scope minus its baseline, ctx-task-inactive, remarks in stored bodies, one store-unreachable warning when down
- 2026-11-28 — specdev task on the store: new/show/list/edit/tick/set/scope/approve/advance/block/drop/done/comment/link/log/brief with gates over the body, versioned writes, conflict refetch, CHANGELOG on done; the Markdown task subsystem and its config are removed; issue is a hidden alias
- 2026-11-28 — task document and pipeline in the store: one Markdown body plus pipeline fields, shared transition table in specdev-api, server refuses illegal moves, a second in-progress task, ready without approval, and auto-blocks past the attempts cap; approve, scope and done-with-quote routes
- 2026-11-28 — projects as records keyed by slug: project.surql, ProjectRepo with ensure on first use, /v1/projects routes, slug in the trust file, specdev init --slug and specdev project list/show/set
- 2026-11-25 — tasks in the store: task.surql (task, task_event, task_link), TaskRepo with versioned writes and task.* telemetry, /v1/tasks routes, specdev issue new/show/list/set/move/comment/link/log/brief; live scenario passed on the cloud
- 2026-11-25 — telemetry: one event envelope for CLI calls, server requests and mail writes in the call log (bodies as lengths); the server copies events into the schemaless event table; specdev events reindex; audit table dropped
- 2026-11-25 — skills teach the mailbox: crew reads msg show and reports with msg reply; orchestrator dispatches graded packages as messages and waits on msg inbox --wait; AGENTS.md block tells workers not to load the specdev skill
- 2026-11-25 — agent mailbox: specdev msg send/reply/show/thread/inbox --wait/close over threads in SurrealDB; schema in database/schema/mail.surql; tests on in-memory SurrealDB (dev-only)
- 2026-11-25 — server connects to SurrealDB Cloud (v4, wss); specdev service health reports server and store; service cargo feature removed

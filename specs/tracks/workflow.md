# Track: workflow

## Goal

The task store and the way agents work with it: tasks in SurrealDB through specdev-server, a pipeline that agents follow on the first try and can't fake cheaply, and the skills and CLI messages that teach it. Evidence comes from real use: the call log (`~/.specdev/logs/calls-*.jsonl`), friction seen in other projects, and the operator.

## State

- **Store:** described in `specs/protocols/store.md`. Embedded SurrealKV by default (2026-12-15), or a remote SurrealDB. Export and import are in `specs/protocols/export.md`.
- **Projects** are records keyed by slug; the trust file maps a checkout to a slug; every task route creates the record on first use.
- **Tasks** live only in the store: one Markdown body plus fields (status, stage, kind, priority, risk, grade, labels, assignee, scope, approval, approved scope, baseline, attempts, blocked reason, slug, version). `specdev task new --slug | show | list | edit | tick | set | scope | approve | advance [--to] | block | drop | done | comment | link | log | brief`; every command takes an id or a slug. Gates run in the CLI over the body (`src/gate.rs`); the server enforces legal moves (`crates/api/src/pipeline.rs`), the `max_in_progress` limit with owner claim and file overlap on a start, approval before ready, the attempts cap, and versions.
- **check and scan** read the store: out-of-scope against the in-progress task's scope minus its baseline, `ctx-task-inactive`, open remarks in open task bodies; one `store-unreachable` warning when down. Old `specdev.toml` task keys warn (`config-legacy`) instead of failing.
- **Mail:** `specs/protocols/client-server.md`, Mail. Workers report done and stuck through it.
- **Telemetry:** `specs/protocols/events.md`.
- **The workflow itself:** `specs/tasks.md` (lifecycle) and `specs/crew.md` (orchestrator and workers).
- **Skills** (`skills/specdev`, `crew`, `orchestrator`) teach the store pipeline.
- Merged 2026-11-30 from `task-store` (units 1–15 landed 2026-11-25 to 2026-11-30), `insights` (the call-log analysis), the agent-friction log of `release-bugs`, and the schema unit of `release-0-5-2`.

## Decisions

- **For the operator first:** hardcoded layout and enums, one operator; generalize from use.
- **Specs are files, tasks are not** (operator 2026-11-26); one Markdown body per task; a write names the version it read.
- **specdev-server owns the store;** one repository per area (`TaskRepo`, `MailRepo`, `ProjectRepo`); nothing else builds SurrealQL, and values are always bound, never formatted into SQL (a hyphenated slug broke a formatted record id, 2026-11-29).
- **Tests on `mem://`** with `kv-mem`, no hand-written store fakes. (The earlier "remote only" decision was reversed on 2026-12-15: embedded is the default.)
- **Task slug** chosen by the agent that creates the task; the 4-character id stays the fixed handle (operator 2026-11-29, 30).
- **Links, not loose strings; the store enforces its own rules** (operator 2026-11-29): see the schema unit.
- **Agent identity is a name** (`--as`, `SPECDEV_AGENT`), coordination, not security; no ACL beyond the project scoping by trusted root (2026-11-29: a cross-project leak was the TUI's shared cache, not the server).
- **The mailbox stays:** the crew reports through it every day. `grade` stays a free label (no size limits).
- **Small graded packages, parallel by crate;** code is written by the workers, the orchestrator plans, reviews and runs the full checks.
- **Parallel tasks** (operator 2026-12-14, kql5): several tasks in progress up to `[pipeline] max_in_progress` (0 = unlimited, the default); a start claims the owner (`assignee`) when it has none; a start whose files overlap an in-progress task is refused unless `--overlap "<reason>"`, logged on both; `task next` and `task conflicts` plan from the task → files graph, `check` guards the real changes; no git worktrees. Details in `specs/tasks.md`, Parallel tasks.
- **Insights go to the operator first,** then into units here; project names of other repos stay out (the repo is public).

## Units

### 1. Pipeline simplification (design; needs the operator's call)

Operator, 2026-11-30: "I think this is a shitshow, we should prevent agents from doing that. Maybe think how to simplify the system?"

- **The case:** another project's orch worked a task for 23 minutes, then wrote the bookkeeping in one Python script: 8 Plan ticks, advance, 4 Acceptance ticks, advance, a Review, advance: 15 writes in a second. Whether any Acceptance command ran can't be told from the store.
- **Why the design invites it:** the ritual costs one write per checkbox and one call per stage, so a capable agent scripts it; the gates check form ("all boxes ticked", "`## Review` not empty"), not substance. The call log said the same in November: stage-by-stage `advance` chains were the top failure source (23 bursts of 2–5 calls within a second, 11 of 14 `advance` failures).
- **Proposal:**
  - fewer states: draft, ready, active, review, done, plus blocked and dropped; no implement/verify/review/fix stages, no attempts counter;
  - Plan boxes are the agent's notes, gating nothing;
  - one evidence call, `specdev task submit <id> --summary "…" --check "<command>: pass" …`, moves active → review in one write and stores one report: files changed since the task started (read from git), changes outside scope, the stated result per Acceptance item; it refuses when nothing in scope changed or an item has no result;
  - review is the operator's: read the report in the TUI and accept (no quoted string since approvals became a flag), the agent records it with `task done`; no agent-written `## Review` gate.
- **Open: should `submit` run the Acceptance commands itself?** Only that makes the evidence real; it breaks "specdev runs no project commands" (`AGENTS.md`). Orch's lean: start without it, add it if stated results turn out false.
- Lands together with unit 2 (one schema sync), then skills, docs and the TUI header follow.

### 2. Schema pass (with unit 1)

- [ ] record links: `project` on task, thread, message and cursor → `project`; `task.parent` → `task`; `message.thread` and `cursor.thread` → `thread`; `message.reply_to` → `message`
- [ ] every project-scoped route ensures the project record first (mail refused "no such project" after the project rows were cleared, 2026-11-29)
- [ ] the store asserts its own rules (stage only while active, if stages survive unit 1; slug formats on every `project` value)
- [ ] drop the empty `goal/plan/acceptance/review/summary` from the api types
- [ ] migrate by export, sync, import (`specdev service export|import`); scenario tests: a task for an unregistered project refused, a dangling parent refused

### 3. `task set` without `--version` for single fields

- [ ] `task set <id> slug|title|priority|… <value>` fetches the current version itself when `--version` is left out; body edits (`task edit`) keep requiring it, since a stale write there overwrites text (2026-11-30: renaming by hand failed with "task set needs --version").

### 4. Agents get it right the first time (from insights)

Re-plan after unit 1: the walks and draft-exit recipes target stages that may go away. What survives any pipeline:
- [ ] refusals name the fix (the call log's top refusals; each message change ships with a test asserting the hint)
- [ ] the call log records a failed `check`'s diagnostic codes, not only "N errors"
- [ ] skill: "read each refusal before the next state command; never chain or script state commands" in the first lines of the pipeline section
- [ ] `scope add` of an in-scope path is a no-op warning; swapped arguments name the right order; `fmt` on a directory says which files it formats
- Evidence (November): 11.5% of CLI calls failed in the first week, 5.3% in the second without skill changes (agents improve with use, so compare like periods); every failure was a refusal, no corrupted state.

### 5. Simplify pass (after unit 1)

One reduction-only package per crate, no behavior change, guided by `specdev stats`: the largest new modules (`crates/server/src/task/surreal.rs`, `src/task.rs`, `src/task/pipeline.rs`, `src/tui/app.rs`, `src/tui/store_worker.rs`). Unit 1 deletes much of the gate code first.

### Agent friction (log first, fix later)

Entries: date, what happened, suggestion. Every so often the operator and orch turn a few into a rule or a change.

- **2026-11-30 — scripted bookkeeping:** see unit 1.
- **2026-11-29 — a worker guessed the cause of a failure:** its report blamed a CLI/server version mismatch for a refused `task new`; the cause was the cloud schema not synced. Suggestion: the refusal names the schema field, and the skill says "a store error naming a field means the schema isn't synced".
- **2026-11-23 — the orchestrator skipped delegation** (a screenshot review done alone with a free worker): record each agent's abilities (vision, browse) in the project; hand visual review to a vision-capable agent.
- **2026-11-23 — a page capture was trusted over the page:** give vision today's date, say the capture is truncated, pair it with HTML checks.
- **2026-11-23 — an agent under test is a subject, not crew:** it ends with a fenced report block the orchestrator can extract.
- **2026-11-23 — herdr `--timeout` is in milliseconds:** a 3600 timeout returns at once; check the output for `"code":"timeout"`.
- **2026-11-22 — two sessions clashed on a shared stand:** one stand run at a time; workers never start shared runs unasked.

### Later

- `task digest` for the orchestrator (and later an operator's assistant such as ZeroClaw, postponed 2026-11-28).
- Orchestrator dispatch tools: split a task into sub-tasks with briefs, list free workers, wait once for all running packages.
- Agent memory (facts with kind, labels, source, superseded); code outline and call graph; spec search: only with evidence of need.
- An embedded on-disk store (`kv-surrealkv`) with the server applying the schema through the SurrealKit library.
- `decide` outcomes: the call log records the answer returned, so uses can be scored (RIGHT/WRONG/UNSURE); a 422 on more than 16 options names the fix.
- Open nits: `REINDEX` duplicated in server and CLI; reindex makes one round trip per line; `check`'s `ctx-task-inactive` reads a command in `ctx.md` such as `` `specdev task list` `` as a reference to a task named `list` (2026-11-30); it should match only ids and slugs.

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --no-default-features
- [ ] cargo test --workspace
- [ ] cargo test --no-default-features
- [ ] cargo clippy --all-targets --all-features -- -D warnings
- [ ] specdev check
- [ ] specdev service health (server up, store connected)
- [ ] `specdev skill update && specdev skill check` (units touching skills)

## Learned

- `surrealdb` 4 pulls AWS-LC into rustls while `ureq` pulls ring; give the HTTP client `rustls-no-provider`.
- `cargo test` at the root covers only the CLI package; the server's tests need `cargo test --workspace`.
- SurrealDB 4 refuses to make a table with rows SCHEMAFULL without a migration clause; tables a background writer may create first (`event`, `event_offset`) are schemaless. A table nobody defined accepts records silently (the project rows before the first sync).
- SurrealDB's engine overflows the default 2 MiB test-thread stack in debug builds; scenario tests run on 32 MiB (`testkit.rs`).
- SurrealDB Cloud's free tier refuses concurrent writes on one connection and wraps those errors; the Pi doesn't, but the serialization stays.
- `record::id(NONE)` is an error: optional record links need `IF … THEN … END` in exports.
- A unique index lets many rows share NONE (`task.slug`).
- clap reads a value starting with `-` as a flag: free-text options need `allow_hyphen_values`.
- The installed binaries go stale while routes change; reinstall both after server or CLI changes, and start the server from `~` so no project `.env` wins.
- herdr drops a pane's name on the first prompt after `/new`; check `herdr agent list` after each reset. A wait for `idle` can catch a pause between two steps: loop until the report arrives.
- Mailbox reports need a fallback: briefs ask for the report as the final answer too.
- Gates held under agent pressure: 47 failures in 409 calls, all refusals, zero corrupted state (2026-11-16).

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

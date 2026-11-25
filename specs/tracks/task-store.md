# Track: task store

## Goal

Tasks move from Markdown files into SurrealDB, so state changes never rewrite a file an agent is editing, agents read only the fields they need, and the crew gets mailboxes. This track builds the minimum base (connection, task layout, repository, mailbox, audit log, TUI) and then keeps growing on top of it. Direction and evidence: `specs/specdev-problems.md`.

## State

The basis is in place (units 1–4, 2026-11-25; details in `CHANGELOG.md` and git):
- **Store:** the server connects to SurrealDB Cloud (v4.0.0) over `wss` (`crates/server/src/database.rs`), with `SURREALDB_*` from `.env` or `~/.specdev/.env`; `specdev service health` reports the server and the store. The release server binary is 7.76 MB. `ureq` uses rustls without its own provider, so AWS-LC is the only one.
- **Schema** in `database/schema/` (`mail.surql`, `event.surql`, plus SurrealKit's `setup.surql`), applied with `surrealkit sync` and in sync in the cloud. The old `audit` table is dropped.
- **Mailbox:** `specdev msg send | reply | show | thread | inbox [--wait] | close` over threads; `MailRepo` is the only mail SurrealQL. It's out of the workflow for now (see "Review after the basis").
- **Telemetry:** one event envelope (`crates/api/src/event.rs`) for CLI calls, server requests and mail writes, in `~/.specdev/logs/calls-YYYY-MM.jsonl`; message bodies are logged as lengths. The server copies events into the schemaless `event` table every 2 s; `specdev events reindex` rebuilds it (live: 58 events loaded, 1,998 old lines skipped, in 13 s).
- **Tests** run on `mem://` with the real schema (dev-only `kv-mem`): 604 pass. A cold test build takes about 4 minutes, and after one, `target/debug/specdev-server` contains the engine (290 MB).
- **Skills:** crew and orchestrator use the mailbox and graded packages, and the `AGENTS.md` block from `specdev init` tells workers not to load the specdev skill. Projects initialized earlier keep the old block, since `init` never rewrites it. The installed skills update after `cargo install --path .` and `specdev skill update`.
- **Tasks in the store** (units 5–7, 2026-11-25): `database/schema/task.surql` (`task`, `task_event`, `task_link`), `TaskRepo` in `crates/server/src/task.rs`, `/v1/tasks/…` routes, and `specdev issue new | show | list | set | move | comment | link | log | brief`, with versioned writes and `task.*` telemetry. Live on the cloud: a full scenario passed, `issue list` takes 0.3–0.4 s. The TUI lists them under `issues` from a snapshot in `~/.specdev/cache/<project>.json`, refreshed every 10 s; `issues (stale)` when the server or the store is down.
- **Store writes are serialized and retried** (R1): a semaphore in `Database` lets one write transaction run at a time, and retryable errors (transaction conflict, "Transaction not found", the cloud's `isolate_memory` overload) are retried up to 5 times with backoff. 12 parallel writes: 1 of 12 succeeded before, 12 of 12 after.
- **Open nits:** `valid_request_id` accepts characters outside base32, so test fixtures use ids like `rm4k7f3a2q9`; `REINDEX`/`Reindex` are duplicated in server and CLI; `specdev-api` needs a version bump (`ServerCall` was removed, task types added); reindex makes about one round trip per line (13 s for 58 events). TUI: issue rows use a synthetic `issue:<id>` path and an extra `IssuesStale` group for the header; refresh runs on the UI thread with a 2 s timeout. `issue move` prints only the new position (the route returns the task, not `from`). The live-trial tasks `czax` and `hmsz` are still in the store.
- **Markdown tasks** (`specdev task …`) keep working unchanged until the cut-over unit.

## Decisions

- **For the operator first.** Hardcoded layout and enums, one operator, no general-purpose configuration. Generalize later from use.
- **Git keeps specs, tracks and workflows.** Only tasks, their timelines, messages, agents and a copy of the telemetry go to the store.
- **specdev-server owns the store.** It holds the connection and credentials; the CLI and TUI reach the store only through the server's socket API. Store commands need a running server, as `stats` does.
- **A repository with a closed set of operations.** All store access goes through one `TaskRepo` trait. Nothing else builds SurrealQL, and there are no free-form queries. The operations:
  - tasks: create, get (whole task or chosen fields), list (filter by status, kind, priority, label, assignee), update fields, transition, link and unlink;
  - timeline: append event, list events;
  - agents: register, list;
  - mailbox: send, inbox, ack;
  - telemetry: stats and reindex (read-only on the app's data).
- **Remote only, no embedded engine** (operator 2026-11-25): embedded engines add too many dependencies and too much build time. The client is `surrealdb` 4.x over `protocol-ws` (`wss://`) to the operator's SurrealDB Cloud instance (v4). Tests run on a full SurrealDB in memory (operator 2026-11-25): `surrealdb` with `kv-mem` sits in the server's `[dev-dependencies]` only, so test builds get the engine and release builds don't. Each test connects to `mem://`, applies the real `database/schema/*.surql`, and runs scenarios through the real repository. No hand-written in-memory fakes. A cloud test still runs only when `SURREALDB_HOST` is set.
- **The server is an integral part of specdev** (operator 2026-11-25): no `store` feature in the server, and the CLI's `service` cargo feature goes away (service commands always built).
- **Schema as `.surql` files in `database/schema/` at the repo root,** SurrealKit's default layout (`SURREALDB_FOLDER` defaults to `./database`). Applied with the installed SurrealKit CLI (`surrealkit sync`, 1.0.0-rc.1); the server never runs schema changes.
- **Connection settings use SurrealKit's names,** so one `.env` serves both: `SURREALDB_HOST`, `SURREALDB_NAMESPACE`, `SURREALDB_NAME`, `SURREALDB_USER`, `SURREALDB_PASSWORD`, `SURREALDB_AUTH_LEVEL` (unset means `root`, a root sign-in; `namespace` or `database` signs in as a user defined on that level).
- **Small work packages, run in parallel** (operator 2026-11-25). Unit 2 went to one coder as a single package: after about an hour its context was 43% full, while the tester sat idle. From now on each unit is an umbrella: before dispatch, the orchestrator lists the unit's packages under a `Packages:` line. Each package has a clear end state, a complexity grade, and the worker it went to. Independent packages go to different workers at the same time, and each package starts with a fresh context.
  - **Graded by complexity, not by time** (the orchestrator estimates time badly). The criteria are observable:
    - **S:** one module, a known pattern, nothing new to learn;
    - **M:** two or three modules, or one new concept (a new table, a new route family);
    - **L:** a new external system, a new layer, or more than three modules. **L is never dispatched; it's split first.**
  - **Calibrated from the record.** Each package report ends with its actual turns, the worker's context % at the end, and minutes. At checkpoints the orchestrator compares them with the grade and adjusts the criteria under Learned. Later this can feed the "task size estimate" decide application in `specs/ideas.md`.
- **Code is written by the opencode workers;** the orchestrator plans, prompts, reviews, runs the full checks, and finishes small leftovers itself. Tracks are edited only by the orchestrator.
- **Optimistic locking.** Every task carries a `version`. Each write names the version it read, and a stale write is refused with the current version.
- **Separate commands while the store is built:** `specdev issue …`, so `specdev task …` on Markdown keeps working. The cut-over unit decides whether `issue` replaces `task`.
- **Agent identity is a name, not a record** (operator 2026-11-25). Workers are fluid: no fixed slots and no `.ws.ron` roster; the orchestrator decides how many workers run and in which roles. A name (`[a-z0-9-]{1,32}`, such as `orch`, `coder`, `coder-2`) comes from `--as` or `SPECDEV_AGENT`; `orch` is the orchestrator. This is coordination, not security: one operator, trusted agents.

### Task layout (hardcoded)

- **Properties:**
  - `id`: short random, such as `k7f3`, unique per project;
  - `project`: the trusted project's id;
  - `title`;
  - `kind`: bug | feature | chore | research | maintenance;
  - `status`: today's stage enum (draft, ready, in-progress with implement/verify/review/fix, approval, done, blocked, dropped);
  - `priority`: p0 | p1 | p2 | p3;
  - `risk`: safe | needs-approval | destructive;
  - `labels`: area labels such as `tui`, `cli`, `server`;
  - `assignee`: an agent id, or none;
  - `parent`: a task id, for units as sub-tasks;
  - `source`: the request it came from;
  - `scope`: paths (kept as a record; whether it gates is an open decision in the direction doc);
  - `created`, `updated`;
  - `version`.
- **Text fields:** `goal`, `plan` (Markdown checklist), `acceptance` (Markdown checklist), `review`, `summary`. No frontmatter and no log inside the text.
- **Links (graph edges):** `blocks`, `relates`, `duplicates`.
- **Timeline (`task_event` records; `event` is telemetry)**, which replaces `## Log` and the report sections: `task`, `at`, `actor`, `kind` (created, set, transition, comment, report, review, approval, remark), `body`, `data`.
- **Storage** (2026-11-25): `database/schema/task.surql` with `task` (SCHEMAFULL, unique `project` + `short`), `task_event`, and `task_link` (`TYPE RELATION IN task OUT task`, `kind`). Ids are 4-character base32 from `RandomIds`. `move` goes to any status (no pipeline rules yet) and records a `transition` event. `set`, `move` and `link` name the version they read; a stale one gets `conflict` (409) with the current version. `comment` only appends.

### Mailbox

Threads are the mailboxes (operator 2026-11-25); tables `thread`, `message` and `cursor`, 6-character prefixed ids, pull-only delivery with `msg inbox --wait`. `orch` sees every thread; any other name sees only the threads it's in. The full layout is in `docs/server.md` (Mailbox). Since units 5–7 the mailbox carries only workers' done and stuck reports; briefs go in the prompt.

### Telemetry (replaces the audit log, operator 2026-11-25)

The goal is statistics for finding bottlenecks. Product history (a task's timeline, cursors, versions) is app data in its own tables; telemetry is never read to decide behaviour, so it can be dropped at any time.

- **One envelope for every event,** CLI and server alike:
  - `id`: time-ordered;
  - `at`: a datetime;
  - `v`: the envelope's version;
  - `source`: `cli` or `server`;
  - `kind`: a dotted name, such as `cli.call`, `mail.post`, `mail.mark_seen`, `task.transition`, `store.error`;
  - `actor` (an agent name or `operator`), `session`, `project` (id and name);
  - `request`: shared by a CLI call, its server request and the store operation behind it;
  - `outcome`: ok, refused or error, plus `error_code`;
  - `ms`: duration;
  - `summary`: one readable line;
  - `data`: a JSON object shaped per kind (a Rust enum). It holds sizes, ids and counts, never bodies or secrets.
- **JSONL files are the source.** Events append to JSONL in `~/.specdev/logs/`. The server reads new lines into a schemaless `event` table in the background, remembering an offset; `specdev events reindex` rebuilds the table from the files. Dropping the table loses nothing, and an event write never fails or blocks a real operation.
- **The questions it should answer:** the slowest and most-failing commands; retry loops; package turnaround (prompt to report); worker idle time; message sizes; `inbox --wait` latency; how the store's speed changes over time.

## Review after the basis (operator 2026-11-25)

Agreed after units 2–4; to be reviewed once the basis is done (unit 4 closed, tasks in the store):

- **Bare-id prompts were poor.** A prompt like "read message m7k2a1" gave a fresh worker too little. The orchestrator should hand over a full brief it writes itself: goal, files, checks, and why the work matters.
- **The mailbox becomes redundant once tasks live in the store.** The task is the brief and its timeline carries the reports, which is a more efficient way to pass instructions around. The operator didn't like how the mailbox was used in this run.
  - **For now:** keep the mailbox code, but stop using it in the workflow. Put the orchestrator and crew skills back to rich prompts, and decide later whether the mailbox stays (for example as crew chat) or goes.
- **Focus next: tasks on the server.**
  - A task stores its brief; a worker gets it with `specdev task brief <id>`, or inline in the prompt.
  - Reports become task comments.
- **Worker model stability.** The worker model was unstable at peak hours (overloads, interrupted turns); the operator has switched the worker model.

## Units

Units 5 and 6 landed (see State and Checkpoints).

### 7. TUI tasks from the store

Goal: the TUI's task views read from the server, with a local snapshot for when the server or the cloud is down. Built: 7A (`src/issue/cache.rs`) and 7B (an `issues` group in the TUI browser); left: 7C, a check by hand with the operator.

7C findings (operator, 2026-11-25), to fix next:

- **Custom render.** The task view is a generic field dump (`kind: … · status: …`, then Goal/Plan headings) and reads badly. Design a dedicated layout for a stored task: header, status line, sections, comments timeline.
- **Not read-only.** `src/tui/browser.rs` marks `Group::Issues` entries `read_only: true` (footer "stored task is read-only"). Stored tasks must be editable from the TUI: edits go through `issue set`/`move`/`comment` with the version, not through a file.

Live queries for push updates come later.

### Later (no plans yet)

- Migrate the Markdown tasks and decide the cut-over (`issue` replaces `task`; `specs/tasks/` retires).
- `issue brief` for workers and `issue digest` for the orchestrator.
- **Orchestrator dispatch:** tools for many small packages instead of one long run per worker:
  - split a task into sub-tasks, each with its brief;
  - list free workers;
  - send one package to a worker, with a fresh context and a rich prompt;
  - wait once for all running packages.

  The aim: no worker idles while another carries an hour of context. How reports flow (mailbox or task comments) is open under "Review after the basis".
- Agent memory (facts with kind, labels, source, superseded).
- Areas as labels mapped to code paths.
- An embedded on-disk store (`kv-surrealkv`), with the server applying the schema itself through the SurrealKit library.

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

- `surrealdb` 4 pulls AWS-LC into rustls while `ureq`'s default features pull ring; two providers make rustls panic at runtime unless one is installed explicitly. Give the HTTP client `rustls-no-provider` so one provider is left.
- `cargo test` at the root covers only the CLI package; the server's tests need `cargo test --workspace`.
- **Calibration, unit 2:** dispatched as one package, which by the criteria was L (a new layer, a new external system, more than three modules). It took one coder 1 h 15 min and ended with its context 46% full (455 k tokens) while the tester sat idle. That confirms the rule to split L work before dispatch.
- **Calibration, unit 3:** two S packages, each on a fresh context and dispatched through the mailbox: P1 (crew skill) took 32 turns in 7 min (about 76 k tokens); P3 (the init block plus two doc lines) took 22 turns in 8 min (about 35%). Both grades held. opencode doesn't know GLM-5.4's context limit, so workers report a token count instead of a percentage.
- **Parallel packages in one working tree collide on the build, not only on files.** In unit 4, P2 and P3 edited different files of the same crate (`crates/server`). Each worker's mid-edit state broke the other's compile, and one worker started a 4-minute cold build in a copy of the tree to get around it. So "independent" has to mean a different crate, or each worker needs its own git worktree. The orchestrator skill's rule ("packages that touch the same files go to one worker") should say "the same crate".
- **Calibration, unit 4:** P1 (S) took 50 turns in 21 min; P3 (S) took 65 turns in 38 min; P2 (M) took 88 turns in 45 min. The S packages ran long because they ran in parallel in a shared tree (see the next entry).
- **SurrealDB 4 refuses to make a table that already has rows SCHEMAFULL** without a migration clause. Tables a background writer may create before `surrealkit sync` runs (`event`, `event_offset`) are schemaless.
- **SurrealDB's engine overflows the default 2 MiB test-thread stack** in debug builds; scenario tests run on a 32 MiB stack (`testkit.rs`).
- **herdr drops a pane's name** on the first prompt after `/new` (every time today), so the orchestrator renames the pane after each reset.
- **Calibration, units 5–7** (full briefs in the prompt, generic workers, parallel packages in different crates): 5A S 12 min; 5B M 30 min; 5B′ S 20 min; 5C M 40 min; 5C′ S 28 min; 6A M 30 min; 6B (live check) 5 min; 7A S 6 min; 7B S 30 min; R1 M 30 min. Workers reported 15–70 k tokens per package. Every grade held. Splitting by crate (server against CLI) gave no build collisions.
- **The stuck path worked:** worker-1 (5C) and worker-2 (7B) each hit a file outside their scope, sent `… stuck` to `orch`, and went idle. Orch made the one-line change and resumed them in minutes. The answer goes into the prompt as well, since the mailbox write itself can fail.
- **SurrealDB Cloud (free tier) refuses concurrent writes** on one connection: `isolate_memory` overloads, retryable transaction conflicts, and "Transaction not found" when two SDK transactions overlap. The server serializes writes and retries them.
- **clap reads a value starting with `-` as a flag** (`--plan "- [ ] one"`): free-text options need `allow_hyphen_values`.
- **The installed `specdev` goes stale** while a track adds commands. Workers fell back to `target/debug/specdev`; the orchestrator reinstalls (`cargo install --path .`) after the CLI changes.

## Checkpoints

- 2026-11-25 — tasks in the store: task.surql (task, task_event, task_link), TaskRepo with versioned writes and task.* telemetry, /v1/tasks routes, specdev issue new/show/list/set/move/comment/link/log/brief; live scenario passed on the cloud
- 2026-11-25 — telemetry: one event envelope for CLI calls, server requests and mail writes in the call log (bodies as lengths); the server copies events into the schemaless event table; specdev events reindex; audit table dropped
- 2026-11-25 — skills teach the mailbox: crew reads msg show and reports with msg reply; orchestrator dispatches graded packages as messages and waits on msg inbox --wait; AGENTS.md block tells workers not to load the specdev skill
- 2026-11-25 — agent mailbox: specdev msg send/reply/show/thread/inbox --wait/close over threads in SurrealDB; schema in database/schema/mail.surql; tests on in-memory SurrealDB (dev-only)
- 2026-11-25 — server connects to SurrealDB Cloud (v4, wss); specdev service health reports server and store; service cargo feature removed

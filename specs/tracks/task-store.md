# Track: task store

## Goal

Tasks move from Markdown files into SurrealDB, so state changes never rewrite a file an agent is editing, agents read only the fields they need, and the crew gets mailboxes. This track builds the minimum base (connection, task layout, repository, mailbox, audit log, TUI) and then keeps growing on top of it. Direction and evidence: `specs/specdev-problems.md`.

## State

- **Connection works** (unit 1, 2026-11-25). The server connects to the operator's SurrealDB Cloud instance (v4.0.0) over `wss`, lazily on first use, and retries after an error (`crates/server/src/database.rs`). `GET /v1/health` and `specdev service health` report the server and the store in one call; live: `store: connected (SurrealDB 4.0.0, ~95 ms)`.
- **Settings:** `SURREALDB_*` come from `.env` in the server's working directory or `~/.specdev/.env`.
- **The CLI's `service` feature is gone;** service commands are always built.
- **Cost of `surrealdb` 4.0.1** (remote client only): the server's release binary went 4.14 → 7.31 MB, and a clean build 20 → 43 s. Justified in `specs/overview.md` (Dependencies).
- **TLS:** `ureq` now runs rustls without its own crypto provider, so AWS-LC (from `surrealdb`) is the only one in the server. `decide` over TLS was verified live afterwards.
- **Mailbox works** (unit 2, 2026-11-25).
  - `database/schema/mail.surql` (thread, message, cursor, audit) is applied to the cloud with `surrealkit sync`, which now reports it in sync.
  - The `MailRepo` (`crates/server/src/mail.rs`, `mail/surreal.rs`) is the only place that builds mail SurrealQL. Each write and its audit row run in one SDK transaction, and ids are validated before any query.
  - Routes are under `/v1/mail/`, and the caller's name comes in the `specdev-agent` header. New error codes: `forbidden` (403), `store_unconfigured` (503), `store` (502).
  - The CLI is `specdev msg send | reply | show | thread | inbox [--wait] | close`.
  - Live trial: orch sent `mcjhf7` to the tester, the tester replied, `inbox --wait` returned after 30 s, the cursor cleared the inbox, and a non-participant got "not found".
- **Tests run on `mem://`** with the real schema (`crates/server/src/testkit.rs`): 558 pass across the workspace, 37 of them new.
- **Costs of testing on `mem://`:**
  - a cold `cargo test --workspace --no-run` takes 249 s, about 3 minutes of it the engine (4 s warm);
  - the release server is 7.76 MB, and its tree has no `kv-mem`;
  - but after a test build, `target/debug/specdev-server` contains the engine (290 MB), because Cargo merges dev features inside a test build.
- **`database/setup.surql`, `database/rollouts/` and `database/snapshots/`** appeared from SurrealKit; whether to commit them is the operator's call.
- **Markdown tasks** (`specdev task …`) keep working unchanged until the cut-over unit.

## Decisions

- **For the operator first.** Hardcoded layout and enums, one operator, no general-purpose configuration. Generalize later from use.
- **Git keeps specs, tracks and workflows.** Only tasks, their timelines, messages, agents and the audit log go to the store.
- **specdev-server owns the store.** It holds the connection and credentials; the CLI and TUI reach the store only through the server's socket API. Store commands need a running server, as `stats` does.
- **A repository with a closed set of operations.** All store access goes through one `TaskRepo` trait. Nothing else builds SurrealQL, and there are no free-form queries. The operations:
  - tasks: create, get (whole task or chosen fields), list (filter by status, kind, priority, label, assignee), update fields, transition, link and unlink;
  - timeline: append event, list events;
  - agents: register, list;
  - mailbox: send, inbox, ack;
  - audit: list (read-only).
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
  - Example for unit 2:
    - schema plus `surrealkit sync` (S);
    - the repository plus `mem://` tests (M);
    - API types plus routes and rights (M);
    - the CLI (S);
    - docs (S). Once the mailbox and tasks are in the store, this becomes the orchestrator's normal tool: a package is a sub-task with its own thread, so dispatching, waiting and reading reports stay cheap (see "Orchestrator dispatch" under Later).
- **Code is written by the opencode workers;** the orchestrator plans, prompts, reviews and runs the full checks. A worker reports in `target/reports/<unit>-<agent>.md` (gitignored), at most 6 bullets, because tracks are edited only by the orchestrator.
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
- **Timeline (`event` records)**, which replaces `## Log` and the report sections: `task`, `at`, `actor`, `kind` (created, set, transition, comment, report, review, approval, remark), `body`, `data`.

### Mailbox

Threads are the mailboxes (operator 2026-11-25): an agent lists its threads and reads a thread to see what's going on. The orchestrator passes a message id in its herdr prompt; the worker reads that message and its thread, then replies.

- **`thread`:** `id` (short), `project`, `subject`, `task` (optional free reference: a task id or a track unit), `participants` (names), `status` (open | closed), `created_by`, `created`, `updated`.
- **`message`:** `id` (short), `project`, `thread`, `from`, `to` (a name, or empty for all participants), `kind` (prompt | report | question | answer | note), `body` (at most 2,000 characters; longer is refused with a hint), `reply_to` (message id), `created`.
- **`cursor`:** `reader`, `thread`, `seen_at`: read state per reader per thread, so a new instance with the same name carries on from it.
- **Ids:** 6-character random base32 with a kind prefix (`t…`, `m…`), short enough to type in prompts. Generated in Rust from `std::hash::RandomState` plus time (no new crate), retried on collision.
- **Rights, checked in the server:**
  - `orch` reads and writes every thread of the project and closes threads;
  - any other name reads only threads it participates in, and a non-participant gets "not found";
  - sending to someone (`--to`) adds them as a participant.
- **Delivery is pull-only.** `msg inbox --wait <secs>` is a long poll: the server re-checks every second until something new arrives or the wait ends (live queries later). Waking a worker stays a `herdr agent prompt` carrying the message id.

### Audit log

- **One `audit` record per write,** in the same transaction as the write: `at`, `actor`, `op`, `record`, `version_before`, `version_after`, `changed` (the field names).
- **Written by the repository, never by callers.** Read-only through `audit list` and a JSONL export for analytics, alongside `~/.specdev/logs`.

## Units

### 3. Skills teach the mailbox

Goal: once the operator has tried the mailbox, the orchestrator and crew skills use it: a prompt carries a message id, workers report with `msg reply`, and the report sections and `target/reports` go away. From the live trial: a fresh worker didn't know that "message mcjhf7" meant `specdev msg` and had to grep the repo, so every prompt names the command (`specdev msg show <mid> --as <name>`) until the crew skill teaches it.

Packages (dispatched 2026-11-25 through the mailbox; reports come back as `msg reply`):
- **P1, crew skill (S), worker in the coder pane:** `skills/crew/SKILL.md`.
  - A prompt carries a name and a message id: read it with `specdev msg show <mid> --as <name>`, and the thread with `msg thread`.
  - Report with `msg reply <mid> --kind report`: at most 6 bullets, ending with the turns, context % and minutes spent.
  - Drop "follow the specdev skill" and the report sections in task files.
  - Roles are assigned per prompt, not fixed.
- **P2, orchestrator skill (M), worker in the tester pane:** `skills/orchestrator/SKILL.md`.
  - Dispatch is a message plus a herdr prompt naming the command and the id; reports are read with `msg inbox --wait` and `msg thread`.
  - Units are umbrellas of graded packages (S/M/L; L is split first), each package on a fresh context, with independent packages in parallel.
  - Rename the pane after `/new`.
  - Drop the fixed coder/tester/researcher roster.
- **P3, workers don't load specdev (S), worker in the coder pane after P1:** the managed `AGENTS.md` block in `src/init.rs` says the specdev skill is for the orchestrator (or a solo agent), and a worker follows its prompt and the crew skill. Update the init tests.

### 4. Task layout and repository

Goal: `database/schema/task.surql` and a `TaskRepo` trait with every task and timeline operation, versioned writes and audit rows, on the plumbing from unit 2. Shared types (task, enums, event) go in `specdev-api`.

### 5. Server routes and `specdev issue` commands

Goal: `issue new | show | list | set | move | comment | link` through the server. Output is compact by default: one line per item, one line on success. `show` takes `--field` to read only a field.

### 6. TUI tasks from the store

Goal: the TUI's task views read from the server. A local snapshot (`~/.specdev/cache/<project>.json`, with the versions seen) shows the last state when the server or the cloud is down; refresh asks the server only for records changed since the snapshot. Live queries for push updates come later.

### 7. Audit export

Goal: `specdev audit` lists and exports the audit log as JSONL for analytics.

### Later (no plans yet)

- Migrate the Markdown tasks and decide the cut-over (`issue` replaces `task`; `specs/tasks/` retires).
- `issue brief` for workers and `issue digest` for the orchestrator.
- **Orchestrator dispatch:** tools for many small packages instead of one long run per worker:
  - split a task into sub-tasks, each with its own thread and a brief;
  - list free workers;
  - send one package to a worker, with a fresh context and the message id in the prompt;
  - a single `msg inbox --wait` across all running packages.

  The aim: no worker idles while another carries an hour of context.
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
- **SurrealDB's engine overflows the default 2 MiB test-thread stack** in debug builds; scenario tests run on a 32 MiB stack (`testkit.rs`).
- **herdr drops a pane's name** on the first prompt after `/new` (every time today), so the orchestrator renames the pane after each reset.

## Checkpoints

- 2026-11-25 — agent mailbox: specdev msg send/reply/show/thread/inbox --wait/close over threads in SurrealDB; schema in database/schema/mail.surql; tests on in-memory SurrealDB (dev-only)
- 2026-11-25 — server connects to SurrealDB Cloud (v4, wss); specdev service health reports server and store; service cargo feature removed

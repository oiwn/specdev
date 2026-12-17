# Local server

`specdev-server` serves the `specdev` CLI over HTTP + JSON on a Unix socket that only your user can open. Stored tasks, projects, and agent mail require it; the same service also provides Rust code stats, parsed with syn and cached per file, decisions from the hosted Jev model on OpenRouter with the API key held only by the server, and health for the task store.

## Install and start

```sh
# or, from a checkout: cargo install --path crates/server
cargo install specdev-server

# advanced: a small server for a remote SurrealDB only (see Task store)
cargo install specdev-server --no-default-features

# or ~/.specdev/.env for every project
printf 'OPENROUTER_API_KEY=...\n' > .env

specdev service start
specdev service status
specdev service health
# after installing a new specdev-server over a running one
specdev service restart
specdev service stop
```

`specdev service start` runs `specdev-server serve` in the background, detached from your terminal, and waits until it answers. The server's output goes to `~/.specdev/logs/server.log`. It looks for the binary in `SPECDEV_SERVER_BIN`, then next to `specdev`, then on `PATH`. `specdev service stop` asks the server to shut down and waits until the socket is gone. The server does not start at login; there is no launchd or systemd unit yet.

**Restart after installing.** `just install-embedded` and `just install-remote` end with `specdev service restart`; after a plain `cargo install`, restart by hand. Installing a new `specdev-server` replaces the binary on disk, but a server that is already running keeps the code it started with until it restarts. Nothing in the version number shows that: development rebuilds all report the same version. The server therefore remembers its binary's modification time when it starts. Once that file has been replaced, touched, or removed, `GET /status` and `GET /health` carry `stale: true`, and `specdev service status` and `specdev service health` end with one line:

```text
specdev-server was reinstalled after it started; run specdev service restart
```

`specdev service restart` stops the running server the way `service stop` does, waits until its socket is gone, then starts a new one the way `service start` does and waits until it answers. With no server running it only starts one and says so. After it, the line is gone. The field is left out while the server is current, so older clients, which don't know it, keep parsing both routes.

To run it in the foreground instead, use `specdev-server serve` and stop it with Ctrl-C; SIGTERM also shuts it down gracefully.

There is no local model and nothing to download. Code stats and every other route work without a key; only `decide` needs one.

## Environment files

`serve` loads `.env` from its working directory first, then `~/.specdev/.env` (`SPECDEV_HOME` moves the latter). Existing environment variables win over both files, and the working-directory file wins over the home file. Missing files are fine. This lets one server serve several projects while keeping shared credentials in one place.

## Decider and key

The server reads `OPENROUTER_API_KEY` after loading those files. The key stays in the server process: the CLI never sees it, and every decision goes through the socket.

With no key, `/status` reports `decider.configured: false` and `decide` returns `decider_unconfigured`; the rest of the server works. Set the key and restart to enable decisions. The model is pinned to `typesafe/jev-1.14`; the `-latest` alias is not used.

Decision support is **experimental**. Results are probabilities and confidence, advisory only: they never approve, block, or change a task, and we are still finding the places where decisions fit into the workflow.

## Task store

By default the store is embedded: SurrealDB v4 running inside the server on SurrealKV, in `~/.specdev/db` (`$SPECDEV_HOME/db`), created with mode 0700. There is nothing to set up: the server opens it at startup and applies the schema from `database/schema/*.surql`, which is built into the binary. `SPECDEV_DB_PATH` moves it to another absolute directory; `SPECDEV_DB_PATH=off` runs the server without a store. Only one server can open the directory: a second one exits at startup and says the store is already open in another process.

The embedded engine has a cost: a clean release build of the server takes several minutes instead of about one, and the binary is about 53 MB instead of 7 MB. Numbers: `specs/binaries.md` (Measurements).

### Remote store (advanced)

When `SURREALDB_HOST` is set, the server uses a remote SurrealDB v4 instance instead, reached over `ws://` or `wss://`. Every build can do this; `cargo install specdev-server --no-default-features` builds a server that can only do this, without the embedded engine, which builds fast and stays small. The server reads `SURREALDB_HOST`, `SURREALDB_NAMESPACE`, `SURREALDB_NAME`, `SURREALDB_USER`, and `SURREALDB_PASSWORD` from the environment files above. `SURREALDB_AUTH_LEVEL` selects `root` (the default), `namespace`, or `database` sign-in. The namespace and database are selected after sign-in.

The connection is lazy: startup does not contact SurrealDB, and the first store operation connects. A failed connection, sign-in, selection, or probe drops the client so the next operation retries. Without `SURREALDB_HOST`, a `--no-default-features` build reports the store as `unconfigured`; that never stops the server. The server never applies schema changes to a remote store; those are applied separately with SurrealKit.

### Schema (remote store)

The schema lives in `database/schema/*.surql` at the repository root, SurrealKit's default layout, and is applied with the SurrealKit CLI. Run it from the repository root: it reads the same `SURREALDB_*` settings, from `.env` in the current directory or from the environment.

```sh
# what would change
surrealkit sync --dry-run
# apply database/schema/*.surql
surrealkit sync
```

Sync makes the database match the files and deletes every definition that is missing from them, so the namespace and database must be specdev's alone; check with `--dry-run` first. Run `surrealkit sync` after the schema changes that add the `project` table, the task body and pipeline fields, qualified mail names, the task `approved` flag (drafts approved before it was added must be approved again), and the `file` and `touches` definitions of the task → files graph; the server never applies or migrates schema itself. It does not need a restart afterwards: it only sends queries.

`GET /health` performs a real health and version round trip. `specdev service health` names the server, the store's endpoint, namespace, and database, and the decider:

```text
server: up (specdev-server 0.3.0, uptime 13s)
store: connected to ws://db.example.net:8000, namespace specdev, database tasks (SurrealDB 4.0.1, 170 ms)
decider: typesafe/jev-1.14 (ready)
```

The endpoint never includes credentials, a path, or a query. Without a decider key the last line is `decider: not configured (set OPENROUTER_API_KEY)`; this alone does not change the exit status. The command exits non-zero only when the server is down or the store is unconfigured or unreachable. `specdev service status` also prints `store: <endpoint>, namespace <namespace>, database <database>` from the loaded settings, without probing the store.

### Export and import

`specdev service export` writes a portable JSON backup of the caller's project; `--all` includes every stored project, and `--project <SLUG>` takes one stored project by name instead of the caller's. `--all`, `--project`, and `import` work from any folder, the home directory included; only the plain export needs the current folder to be a trusted project. The two flags cannot be combined; an invalid slug is refused before any request, an unknown project is 404, and nothing is created by asking. Without `-o <FILE>` the document goes to stdout, pretty-printed with a trailing newline. With `-o`, the file is replaced atomically and text output is a one-line count summary. `--format json` always prints the document itself; `--format toon` emits the document in TOON.

The file contains the format version and export watermark, plus each project's metadata, tasks, task events, task links, mail threads, messages, and read cursors. Task, event, and cursor record keys, thread and message ids, and task-link endpoints are preserved so an import can recreate the rows and their links exactly. It does not contain call-log JSONL files, code-stat caches, the task → files graph (the `file` and `touches` records of the files each task plans to change), or trusted filesystem roots, and it includes message bodies, so keep it private. The graph is left out on purpose: the CLI derives it from task scopes and sends it again at the next start, `specdev task conflicts`, or `specdev task next`, so an import needs no extra step to restore it.

`specdev service import <FILE|->` reads a backup from a file or stdin (`-`) and sends it to the new store. `--dry-run` validates the whole restore and reports counts without writing; `--replace` overwrites records with the same keys, a project's metadata included. Without `--replace`, a project the store already has is kept as it is and only its rows are imported, beside the tasks, events, links, and mail already there; the result says `existing project kept`. Any other clash refuses the import and names the first existing key, and nothing is written: a task, event, link, thread, message, or cursor key already present, or a short id or slug that another task of the project uses. Text output has one line per project; `--format json` prints the server's reply. Both transfer commands allow ten minutes for the server to answer.

To move one project's tasks to another machine, export it by name and import the file there. If the other machine already has the project, with a task made there, that record is kept and gains the imported rows:

```sh
specdev service export --project alpha -o alpha-export.json

# On the other machine, with its server running:
specdev service import alpha-export.json
```

To move a whole store, for example from SurrealDB Cloud to a Raspberry Pi:

```sh
specdev service export --all -o store-export.json

# With the new store's SURREALDB_* settings,
# apply its schema first.
surrealkit sync --dry-run
surrealkit sync

# Put the new store's SURREALDB_* settings in the server's .env,
# then restart.
specdev service stop
specdev service start

specdev service import store-export.json --dry-run
specdev service import store-export.json
```

## Tasks

Tasks live only in the store (`database/schema/task.surql`); there are no Markdown task files. The `task` table holds a project-scoped four-character base32 `short` id, title, kind, status, optional stage, priority, risk, labels, assignee, parent, source, scope, Markdown `body`, free-text grade, attempts, blocked reason, whether the draft is approved, approved scope, start baseline, timestamps, and `version`. The `task_event` table is the append-only timeline (created, set, transition, draft approval, scope, blocked, dropped, accepted, an owner claim, an overlap override, and comment-like events). The `task_link` relation holds directed `blocks`, `depends`, `relates`, and `duplicates` links between tasks of one project.

The `file` table and the `touches` relation hold the task → files graph: for each task, the repository files its scope covers, as the CLI resolved them. The server can't see the repository, so the CLI sends each task's whole set through `POST /tasks/{id}/files` before anything reads the graph (a start, `task conflicts`, `task next`). The graph is derived from scopes an agent wrote, so it is a planning aid; `specdev check` remains the guard against the real changes.

Every write goes through one repository (`crates/server/src/task.rs`). A change names the version it read; a stale one gets 409 `conflict` with the current version, so two agents never overwrite each other silently. The server refuses illegal status/stage moves, draft → ready without recorded approval, and a start (ready → in-progress) that breaks the parallel rules: more tasks in progress than the caller's `max_in_progress` (0 or absent is unlimited), or files that overlap an in-progress task's when no `overlap_reason` was sent. A start also claims the task for the actor when it has no owner (`assignee`), and with a reason it records an `overlap` event on the started task and on each task it overlaps. The limit, the claim, and the overlap check run in the move's transaction, so two agents starting at once can't both pass. A verify → fix move increments `attempts`; when the supplied `max_attempts` cap is exceeded, the server blocks the task with `repair budget exhausted` instead. The CLI checks Markdown body gates before sending each move. Each write also logs a `task.*` telemetry event with ids, versions, and sizes, never body text. The CLI side is `specdev task` (see [CLI reference](../skills/specdev/references/cli.md#tasks)).

## Projects

Projects are stored records keyed by a stable slug (`database/schema/project.surql`). Each has a display `name`, `description`, lifecycle `status` (`active`, `paused`, or `archived`), optional `remote`, and timestamps. The slug is the project folder's name, lowercased and normalized, and the server ensures a project record on the root's first store request if none exists. New records start `active`; existing metadata is unchanged. Slugs are 1–32 lowercase letters, digits, or hyphens, without edge hyphens.

`GET /projects` lists every stored project. `GET /projects/{slug}` reads one, and `POST /projects/{slug}/set` patches its name, description, status, or remote. A trusted caller may read or update any stored project; an unknown slug is 404, an invalid slug or patch is 422. `POST /projects/{slug}/rename` changes the slug itself. The CLI side is `specdev project list|show|set|rename` (see [CLI reference](../skills/specdev/references/cli.md#projects)).

### Moving or renaming a project

The slug comes from the folder name, so after you rename a project folder the CLI looks for tasks under the new name and finds none; the tasks are still stored under the old one. In the renamed folder, run:

```sh
# trust the new path, then move the tasks
specdev init
specdev project rename <old-slug>
```

`project rename` shows how many tasks, threads, and messages move and asks before it writes; it needs a terminal, so an agent can suggest it but you run it. In one transaction it renames the project record, every task, and the mail (including addresses such as `orch@<old-slug>`); task history and links follow their tasks. It refuses when the new slug already has tasks or mail. Afterwards it points the old entry in `~/.specdev/trusted.toml` at the new folder. `specdev init` in a renamed folder prints a hint naming the vanished folder. Two project folders with the same name are not supported.

## Mailbox

Threads are the mailboxes: an orchestrator starts a thread with a worker (or posts into one), a worker reads the message and its thread and replies, and the orchestrator's inbox lists threads with news. Messages live in the store, so nothing depends on a file an agent is editing or on a report on disk. The CLI side is `specdev msg` (see [CLI reference](../skills/specdev/references/cli.md#mailbox)).

- **Addresses:** participants, creators, senders, recipients, and cursor readers are stored as qualified `name@project-slug` addresses (`database/schema/mail.surql`). A bare CLI name means the caller's project. A new thread belongs to its recipient's project, and later messages stay in that project. The recipient project must already exist; an unknown slug is refused before anything is written.
- **Who is calling:** the `specdev-agent` header carries the agent's name (`[a-z0-9-]{1,32}`); the CLI sends it from `--as` or `SPECDEV_AGENT`, and the TUI's mail screen sends `tui` on the two read-only watch routes. A missing or invalid name is a 400. This is coordination, not security: anyone who can reach the socket may use any name.
- **Rights:** the `orch` of a thread's owning project reads and writes every thread of that project and is the only one who closes them. Any participant may read and write its threads from any project; for anything else it gets `404 not_found`, as if the thread didn't exist. A foreign `orch` has only its participant rights. The two read-only watch routes (`GET /mail/threads` and `GET /mail/threads/{id}`) are scoped by the caller's project instead: any caller of a project, `tui` included, sees every thread of that project, open or closed, and reading them never moves a seen cursor or writes anything, so `tui` gets no inbox state.
- **Records:** a `thread` (id `t…`, project, subject, optional task record, qualified participants, open or closed) holds `message`s (id `m…`, project, qualified sender and recipient, kind `prompt | report | question | answer | note`, a body of at most 2,000 characters, an optional `reply_to`). An empty message recipient means all participants. A thread's task id resolves within the thread's project. A `cursor` per qualified reader and thread remembers what was read, so a new instance with the same name carries on from it.
- **Telemetry, not audit:** each write (a thread created, a message posted, a cursor moved, a thread closed) and each read-only watch call (a thread list, a thread read, by `tui` or any other caller) is logged as a `mail.*` event in the call log under the caller: ids, kind, body length, recipient and participants added, never the body. Nothing is written to the store inside the mail transaction, so the `event` table (below) can be dropped at any time.

## Events

- **The JSONL files are the source.** The CLI and the server append one event envelope per call, request and mail write to `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (see [call log](commands.md#call-log)).
- **The `event` table is a copy** (`database/schema/event.surql`, schemaless). Every 2 seconds a background reader loads new lines into it, keyed by the envelope's `id`, and records how far it has read each file in `event_offset` in the same transaction. Lines without `v` and `id` (from before the envelope) are skipped.
- **Never in the way:** the reader takes no lock a request needs, gives up a store call after 30 s, and retries a refused batch line by line.
- **Rebuild:** `POST /events/reindex` (CLI: `specdev events reindex`) clears both tables and loads every file again, so dropping `event` loses nothing.
- **Delivery is pull-only:** `GET /mail/inbox?wait=<secs>` is a long poll. The server asks the store again every second until something new arrives or the wait ends (at most 3,600 seconds); a shutdown ends it at once. `SPECDEV_SERVER_TIMEOUT_SECONDS` bounds `decide` only, never this route.

```sh
curl --unix-socket ~/.specdev/specdev-server.sock \
  -H "specdev-root: $PWD" -H "specdev-agent: orch" \
  -H 'content-type: application/json' \
  -d @- http://localhost/mail/send <<'EOF'
{"to":"coder","subject":"Unit 2","task":"k7f3",
 "body":"implement unit 2"}
EOF

curl --unix-socket ~/.specdev/specdev-server.sock \
  -H "specdev-root: $PWD" -H "specdev-agent: coder" \
  "http://localhost/mail/inbox?wait=30"
```

Without store settings the store-backed routes answer `503 store_unconfigured`; when the store cannot be reached they answer `502 store`.

## Socket

The server listens on `~/.specdev/specdev-server.sock` (`SPECDEV_HOME` moves `~/.specdev`; `SPECDEV_SERVER_SOCKET` sets the full path). A missing directory is created with mode 0700, and the socket gets mode 0600, so only your user can connect. There is no TCP port and no token.

- A second `serve` while one is running exits with "already running".
- A socket file left by a crashed server is removed at startup. A regular file at that path is never removed; the server exits with an error instead.
- Graceful shutdown removes the socket.

## Project identity

Callers send their working directory in the `specdev-root` header; the `specdev` CLI does this for you. The server serves only projects trusted with `specdev init`, which asks once per project and records the root in `~/.specdev/trusted.toml`; `specdev init -y` trusts without asking. The project slug is the folder name, lowercased and normalized (an older trust entry may still carry an explicit `slug`, which is honoured); after a folder rename, see [Moving or renaming a project](#moving-or-renaming-a-project). A project is a git root (it contains `.git`); a directory inside a trusted root resolves to that root, and nested trusted roots resolve to the longest match.

The header must be an absolute path without `.` or `..` parts and is never rewritten. A path spelled through a symlink (`/tmp/x` for `/private/tmp/x`) must match the spelling `init` recorded. The server reads the trust file on every request and never writes it.

## API

The CLI and server are released together; there is no route versioning.

Every error is an HTTP status plus `{"error": {"code": "...", "message": "..."}}`:

- 400 `bad_request`: malformed JSON, header, path, or query.
- 403 `untrusted`: the header names no trusted project. 403 `forbidden`: the agent sees the thread but may not close it (`close` is for its project's `orch`).
- 404 `not_found`: unknown route; the CLI and server versions may not match. Also a task, project, mail thread, or message that does not exist or that the caller may not see.
- 409 `conflict`: a versioned task write names a stale version; the message names the current version.
- 422 `invalid_request`: the body breaks a limit or rule (an illegal task move, an invalid project patch, a message over 2,000 characters, a closed thread).
- 500 `internal`: a code refresh or the decision worker failed.
- 502 `upstream`: OpenRouter refused or failed the call; the message has its status and body snippet. 502 `store`: the remote store refused or failed a task, project, mail, or event request.
- 503 `busy` (with `Retry-After`): the decide queue is full. 503 `decider_unconfigured`: the server has no `OPENROUTER_API_KEY`. 503 `store_unconfigured`: no `SURREALDB_*` settings, so store-backed routes cannot run.
- 504 `deadline`: the request waited past the server deadline.

Routes:

- `GET /status`: version, the decider (pinned model, whether it is configured, calls, last duration, last and total cost in USD, the last error), the pre-0.3 local-model shape for older CLIs, the decide queue, the configured store identity (sanitized endpoint, namespace, database, and auth level), and, when the root header is sent, the resolved project or why there is none. It never fails on identity and stays responsive while a call runs. It carries `stale: true` when the server's binary was replaced or removed since the server started; the field is left out otherwise.
- `GET /health`: server version and uptime, the decider model and configuration, plus the store state: `connected` with the sanitized endpoint, namespace, database, auth level, SurrealDB version, and round-trip milliseconds; `unconfigured`; or `error` with a message. It reads decider state without making a model call. `stale: true` appears as on `/status`. Always answers 200; the CLI derives its exit status from the server and store states.
- `GET /project`: the resolved trusted-root identity (`id` is the slug, plus `name` and `root`); needs the root header. This is not the stored project metadata record.
- `POST /project/reset`: drops the project's code-stat cache, which rebuilds on the next request; needs the root header and returns the resolved identity.
- `GET /projects`: every stored project, ordered by slug; needs the root header and ensures the caller's project record.
- `GET /projects/{slug}`: one stored project by slug; needs the root header.
- `POST /projects/{slug}/set` `{"name"?, "description"?, "status"?, "remote"?}`: patches stored metadata; `remote: null` clears it. Needs the root header and at least one field.
- `POST /projects/{slug}/rename` `{"to", "dry_run"?}`: moves the project record, its tasks, and its mail to the new slug in one transaction and returns `{"from", "to", "dry_run", "tasks", "threads", "messages", "cursors"}`; `dry_run` only counts. An unknown source is 404, an invalid slug 422, and a target that already has tasks or mail 409; an empty project record under the target slug (as an earlier command in the renamed folder creates) is replaced.
- `POST /code/stats`: `{"paths": ["src", "build.rs"]}`; needs the root header. Paths are files or directories relative to the header's directory and must stay inside the project (no absolute paths, no `..`, no symlink escapes; a missing path is a 400). Directories are walked for `.rs` files, skipping `target/`, dot-directories, and symlinks. Returns `{"files": [{"path", "functions": [{"name", "line", "complexity", "nesting", "length"}], "parse_error"}]}`: raw metrics, no thresholds. A file that doesn't parse is a finding with `parse_error`, not a failure.
- `POST /shutdown`: stops the server gracefully; requests in flight finish first.
- `POST /decide`: a state string plus up to 8 boolean, choice, or score questions; returns per question `type`, probabilities, `top`, confidence, `legend` when the model supplies one, and a `score` for numeric options. The server maps `boolean` to the model's `noul`; answers stay probabilities, never generated text. Results are advisory; they do not authorize actions or change task state. Limits: 64 KiB body, 16 KiB state, 4 KiB instructions per question, 2 to 16 criteria.
- `POST /mail/send` `{"to", "body", "kind"?, "thread"?, "subject"?, "task"?, "reply_to"?}`: needs the root and agent headers. Without `thread` it starts a thread (`subject` required, `task` optional) whose first message this is; with `thread` it posts into that thread and takes no `subject` or `task`. `to` is `name` or `name@slug`, or empty for all participants when posting; a new thread belongs to the recipient's project, and a new recipient joins an existing thread. Returns `{"id", "thread"}`.
- `GET /mail/message/{id}`: the message, its thread, and the thread's message count; marks the message seen for the reader.
- `GET /mail/thread/{id}`: the thread, its messages oldest first, and the ids the reader had not seen; marks the thread seen.
- `GET /mail/inbox?wait=<secs>`: `{"threads": [{"thread", "unseen", "latest"}]}`, newest activity first; a long poll with `wait`.
- `GET /mail/threads`: needs the root and agent headers. `{"threads": [{"id", "subject", "participants", "count", "updated", "status"}]}` for every thread of the caller's project, open and closed, newest activity first; any caller of the project, `tui` included, may use it, and it changes nothing (no cursor moves). Logs a `mail.list_threads` event under the caller.
- `GET /mail/threads/{id}`: needs the root and agent headers. `{"thread", "messages"}`, the thread and all its messages oldest first; any caller of that thread's project, `tui` included, may use it, another project's thread is `404 not_found`, and it changes nothing (no cursor moves). Logs a `mail.read_thread` event under the caller.
- `POST /mail/close` `{"thread"}`: closes the thread (its project's `orch` only) and returns it.
- `POST /tasks` (a new draft: `title`, `kind`, optional `priority`, `risk`, `labels`, `parent`, `source`, `scope`, `body`) returns the task; `GET /tasks?status=&kind=&priority=&label=&assignee=&updated_since=` returns `{"tasks"}`, newest change first. Every task route needs the root header; the agent header names the actor (`operator` without it).
- `GET /tasks/{id}[?fields=a,b]`: `{"task", "links"}`, the task limited to the named fields when given.
- `POST /tasks/{id}/set` `{"version", "patch", "intent"?}`: patches task fields, including the complete Markdown `body`, and returns the task at its new version. `intent` says what a body write did (`tick`, `remark` with `add`/`reword`/`delete`, or `edit` with per-section added and removed line counts); the `set` event stores it with the patched field names and the old and new values of changed non-body fields, so timelines can say what changed.
- `POST /tasks/{id}/delete` `{"version"}`: deletes a done or dropped task with its timeline events and its links in both directions, and returns `{"id"}`. An open task is refused (422); a stale version is a 409 `conflict`.
- `POST /tasks/{id}/approve` `{"version"}`: marks a draft approved and returns the updated task.
- `POST /tasks/{id}/scope` `{"version", "add", "remove", "reason"}`: changes implementation scope with a recorded reason and returns the updated task.
- `POST /tasks/{id}/move` `{"version", "status", "stage"?, "reason"?, "max_attempts"?, "baseline"?, "max_in_progress"?, "overlap_reason"?}`: makes one legal move and returns the task plus its `from` position. `reason` is required for blocked or dropped, `max_attempts` caps a verify → fix repair, and `baseline` records files already changed when ready work starts. `max_in_progress` is the caller's `[pipeline] max_in_progress` (0 or absent = unlimited), read only by a start, and `overlap_reason` (at most 4,000 characters) lets a start go ahead although the task's files overlap an in-progress task's; without it such a start, like one past the limit, is a 422 `invalid_request` naming the tasks and paths.
- `POST /tasks/{id}/files` `{"files": ["src/lib.rs", "src/search.rs"]}`: replaces the files the task plans to change with the whole set, creating `file` rows as needed, and returns `{"task", "files"}` with the stored set (distinct and sorted). `GET` on the same route returns that reply for the stored set; an empty list clears it. Paths are project-relative in canonical spelling (`/`-separated segments that are none of them empty, `.`, or `..`), at most 1,024 characters each, at most 10,000 per task, and no two the same; anything else is a 422. The request carries no version: a later sync replaces an earlier one.
- `GET /tasks/conflicts[?task=<id>]`: `{"conflicts": [{"a", "b", "paths"}]}`, the pairs of the caller's open tasks (neither done nor dropped) that plan to change the same file, `a` being the lower id and the pairs ordered by `a`, then `b`. With `task` (an id or slug) only the pairs that include it; an unknown task is 404.
- `POST /tasks/{id}/link` `{"version", "to", "kind", "remove"?}`: adds or removes a directed link and returns the source task at its new version. Versioned task writes return 409 `conflict` with the current version on a stale write.
- `POST /tasks/{id}/comment` `{"kind", "body"}` returns the timeline event; `GET /tasks/{id}/events` returns `{"events"}`, oldest first.
- `POST /events/reindex`: rebuilds the `event` table from the JSONL files and returns the counts loaded, skipped and failed.
- `GET /export[?all=true | ?project=<slug>]`: a portable backup of the trusted caller's project, every stored project with `all=true`, or the one stored project that `project` names. The two scopes together or an invalid slug are 422, an unknown project is 404, and asking creates no record.
- `POST /import` `{"export", "dry_run"?, "replace"?}`: validates and restores a backup, returning per-project counts, whether rows were written, and `project_kept` when a project the store already had was kept as it is.

Check it by hand with curl:

```sh
curl --unix-socket ~/.specdev/specdev-server.sock \
  http://localhost/status
curl --unix-socket ~/.specdev/specdev-server.sock \
  http://localhost/health
curl --unix-socket ~/.specdev/specdev-server.sock \
  -H "specdev-root: $PWD" http://localhost/project
curl --unix-socket ~/.specdev/specdev-server.sock \
  -H 'content-type: application/json' \
  -d @- http://localhost/decide <<'EOF'
{"state":"tests pass","questions":{"ready":{
  "type":"boolean","instructions":"Is it ready?"}}}
EOF
```

## Cache

The server keeps its cache in plain in-memory maps. It starts empty on every start and writes nothing to disk or inside projects. Entries are keyed by project, so projects never see each other's data, even for the same relative paths. A project gets an entry the first time a request resolves it.

Code stats are cached per file and reused while the file's modification time and size are unchanged; a changed file is parsed again on the next request, and a deleted file leaves the cache when its directory is walked again. One refresh runs at a time, so concurrent requests parse a file once. Status reports project, file, and function counts, plus `parses`: the number of files parsed since the start, which stays the same when a request is served from the cache.

Metrics: cyclomatic complexity is 1 per function plus each `if`, `while`, `for`, match arm, `&&`, `||`, and `?`; closures count toward the enclosing function and nested functions get their own entry. Nesting is the deepest chain of if, loop, and match blocks. Length is the function item's line span.

## Decider and concurrency

Each request is its own connection, and the server handles many at once. One worker thread runs decisions, one call at a time, behind a bounded queue; the queue is also the rate guard for OpenRouter. Queue overflow is a retryable 503; expired or abandoned queued work is skipped. A running upstream call finishes normally and can delay shutdown.

An HTTP call is bounded by `SPECDEV_SERVER_TIMEOUT_SECONDS`. That deadline is the decide request's; the inbox long poll is bounded by its own `wait` and by shutdown. OpenRouter failures (bad key, rate limit, timeout, malformed reply) are a 502 `upstream` with the upstream status and a short body snippet; they do not stop the server. Every successful call logs `usage.cost` at `info`, and the running total is on `/status`.

## Settings

- `OPENROUTER_API_KEY`: hosted Jev key. `.env` in the server's working directory and `~/.specdev/.env` are loaded at startup; a variable already in the environment wins.
- `SPECDEV_DB_PATH`: the embedded store's directory, an absolute path, default `$SPECDEV_HOME/db`; `off` runs without a store. Not in `--no-default-features` builds.
- `SURREALDB_HOST`: remote SurrealDB `ws://` or `wss://` endpoint; when set, it replaces the embedded store.
- `SURREALDB_NAMESPACE`, `SURREALDB_NAME`: namespace and database selected after sign-in.
- `SURREALDB_USER`, `SURREALDB_PASSWORD`: sign-in credentials, held only by the server.
- `SURREALDB_AUTH_LEVEL`: `root` (default), `namespace`, or `database`.
- `SPECDEV_SERVER_SOCKET`: socket path, default `$SPECDEV_HOME/specdev-server.sock`.
- `SPECDEV_SERVER_BIN` (read by the CLI): the server binary `specdev service start` and `specdev service restart` run.
- `SPECDEV_AGENT` (read by the CLI): the agent's name for `specdev task` and `specdev msg`, when `--as` is not given.
- `SPECDEV_SERVER_QUEUE_CAPACITY`: waiting decide requests, default `8` (1 to 1024).
- `SPECDEV_SERVER_TIMEOUT_SECONDS`: decide deadline, default `30` (1 to 3600); also the upstream HTTP timeout.
- `SPECDEV_SERVER_LOG`: stderr log filter, default `info`. Takes a level (`debug`) or a `target=level` list. `RUST_LOG` is ignored.
- `SPECDEV_CALL_LOG`: `0` turns off the call log.

At `info`, the log shows startup settings, whether a decider is configured, and one line per request with method, path, status, and time; decide lines add the question count, queue wait, call duration, `cost_usd`, and token counts. At `debug`, each decision answer's raw JSON is logged (the provider's answer only, never the request state or questions, the API key, or headers), so a shape drift from the documented reply can be diagnosed from `~/.specdev/logs/server.log`. Request content (state, questions), the API key, and the root header are never in this log.

The separate call log, `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (user-only), gets one `server.request` event per request: method, path, status, body size, outcome, error code and duration, with the CLI's `specdev-request` id so both sides of a call share it. Mail writes and the two read-only watch routes add `mail.*` events, the watch routes under the caller (`tui` for the TUI). Request bodies are not logged. The CLI writes its own events to the same files. See [call log](commands.md#call-log).

## From the CLI

The `specdev` CLI is always built with the service client: `specdev service start|stop|restart` run, stop, and restart the server (restart it after installing a new server binary); `specdev service status` shows the server, decider, configured store, queue, the current project, and the cache; `specdev service health` checks the server and remote store and reports the store identity and decider configuration; both end with a line naming the command to run when the running server is older than its binary; `specdev task` drives stored tasks; `specdev project list|show|set` manages stored project metadata; `specdev stats` reports code stats with hotspots flagged against the project's thresholds; `specdev decide` sends a JSON request from stdin and prints the answers as text, json, or toon; `specdev msg` reads and writes the mailbox; `specdev status` shows in one line whether the server is up. See [commands](commands.md#server-commands).

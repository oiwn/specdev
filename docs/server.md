# Local server

`specdev-server` serves the `specdev` CLI over HTTP + JSON on a Unix socket that only your user can open. Stored tasks, projects, and agent mail require it; the same service also provides Rust code stats, parsed with syn and cached per file, decisions from the hosted Jev model on OpenRouter with the API key held only by the server, and health for the remote SurrealDB store.

## Install and start

```sh
cargo install specdev-server      # or, from a checkout: cargo install --path crates/server
printf 'OPENROUTER_API_KEY=...\n' > .env   # or ~/.specdev/.env for every project
specdev service start
specdev service status
specdev service health
specdev service stop
```

`specdev service start` runs `specdev-server serve` in the background, detached from your terminal, and waits until it answers. The server's output goes to `~/.specdev/logs/server.log`. It looks for the binary in `SPECDEV_SERVER_BIN`, then next to `specdev`, then on `PATH`. `specdev service stop` asks the server to shut down and waits until the socket is gone. The server does not start at login; there is no launchd or systemd unit yet.

To run it in the foreground instead, use `specdev-server serve` and stop it with Ctrl-C; SIGTERM also shuts it down gracefully.

There is no local model and nothing to download. Code stats and every other route work without a key; only `decide` needs one.

## Environment files

`serve` loads `.env` from its working directory first, then `~/.specdev/.env` (`SPECDEV_HOME` moves the latter). Existing environment variables win over both files, and the working-directory file wins over the home file. Missing files are fine. This lets one server serve several projects while keeping shared credentials in one place.

## Decider and key

The server reads `OPENROUTER_API_KEY` after loading those files. The key stays in the server process: the CLI never sees it, and every decision goes through the socket.

With no key, `/v1/status` reports `decider.configured: false` and `decide` returns `decider_unconfigured`; the rest of the server works. Set the key and restart to enable decisions. The model is pinned to `typesafe/jev-1.14`; the `-latest` alias is not used.

Decision support is **experimental**. Results are probabilities and confidence, advisory only: they never approve, block, or change a task, and we are still finding the places where decisions fit into the workflow.

## Task store

The store is a remote SurrealDB v4 instance reached over `wss://`; there is no embedded engine. The server reads `SURREALDB_HOST`, `SURREALDB_NAMESPACE`, `SURREALDB_NAME`, `SURREALDB_USER`, and `SURREALDB_PASSWORD` from the environment files above. `SURREALDB_AUTH_LEVEL` selects `root` (the default), `namespace`, or `database` sign-in. The namespace and database are selected after sign-in.

The connection is lazy: startup does not contact SurrealDB, and the first store operation connects. A failed connection, sign-in, selection, or probe drops the client so the next operation retries. Missing settings report `unconfigured`; they never stop the server. The server never applies schema changes; those are applied separately with SurrealKit.

### Schema

The schema lives in `database/schema/*.surql` at the repository root, SurrealKit's default layout, and is applied with the SurrealKit CLI. Run it from the repository root: it reads the same `SURREALDB_*` settings, from `.env` in the current directory or from the environment.

```sh
surrealkit sync --dry-run   # what would change
surrealkit sync             # apply database/schema/*.surql
```

Sync makes the database match the files and deletes every definition that is missing from them, so the namespace and database must be specdev's alone; check with `--dry-run` first. Run `surrealkit sync` after the schema changes that add the `project` table, the task body and pipeline fields, and qualified mail names; the server never applies or migrates schema itself. It does not need a restart afterwards: it only sends queries.

`GET /v1/health` performs a real health and version round trip. `specdev service health` prints the server and store on separate lines and exits non-zero unless the store is connected.

## Tasks

Tasks live only in the store (`database/schema/task.surql`); there are no Markdown task files. The `task` table holds a project-scoped four-character base32 `short` id, title, kind, status, optional stage, priority, risk, labels, assignee, parent, source, scope, Markdown `body`, free-text grade, attempts, blocked reason, draft approval, approved scope, start baseline, timestamps, and `version`. The `task_event` table is the append-only timeline (created, set, transition, draft approval, scope, blocked, dropped, accepted, and comment-like events). The `task_link` relation holds directed `blocks`, `depends`, `relates`, and `duplicates` links between tasks of one project.

Every write goes through one repository (`crates/server/src/task.rs`). A change names the version it read; a stale one gets 409 `conflict` with the current version, so two agents never overwrite each other silently. The server refuses illegal status/stage moves, a second in-progress task in one project, and draft → ready without recorded approval. A verify → fix move increments `attempts`; when the supplied `max_attempts` cap is exceeded, the server blocks the task with `repair budget exhausted` instead. The CLI checks Markdown body gates before sending each move. Each write also logs a `task.*` telemetry event with ids, versions, and sizes, never body text. The CLI side is `specdev task` (see [CLI reference](../skills/specdev/references/cli.md#tasks)).

## Projects

Projects are stored records keyed by a stable slug (`database/schema/project.surql`). Each has a display `name`, `description`, lifecycle `status` (`active`, `paused`, or `archived`), optional `remote`, and timestamps. This store identity is separate from the trusted-root identity: `specdev init --slug <SLUG>` records the slug for a git root, and the server ensures a project record on the root's first store request if none exists. New records start `active`; existing metadata is unchanged. Slugs are 1–32 lowercase letters, digits, or hyphens, without edge hyphens.

`GET /v1/projects` lists every stored project. `GET /v1/projects/{slug}` reads one, and `POST /v1/projects/{slug}/set` patches its name, description, status, or remote. A trusted caller may read or update any stored project; an unknown slug is 404, an invalid slug or patch is 422, and the slug itself cannot be changed. The CLI side is `specdev project list|show|set` (see [CLI reference](../skills/specdev/references/cli.md#projects)).

## Mailbox

Threads are the mailboxes: an orchestrator starts a thread with a worker (or posts into one), a worker reads the message and its thread and replies, and the orchestrator's inbox lists threads with news. Messages live in the store, so nothing depends on a file an agent is editing or on a report on disk. The CLI side is `specdev msg` (see [CLI reference](../skills/specdev/references/cli.md#mailbox)).

- **Addresses:** participants, creators, senders, recipients, and cursor readers are stored as qualified `name@project-slug` addresses (`database/schema/mail.surql`). A bare CLI name means the caller's project. A new thread belongs to its recipient's project, and later messages stay in that project. The recipient project must already exist; an unknown slug is refused before anything is written.
- **Who is calling:** the `specdev-agent` header carries the agent's name (`[a-z0-9-]{1,32}`); the CLI sends it from `--as` or `SPECDEV_AGENT`. A missing or invalid name is a 400. This is coordination, not security: anyone who can reach the socket may use any name.
- **Rights:** the `orch` of a thread's owning project reads and writes every thread of that project and is the only one who closes them. Any participant may read and write its threads from any project; for anything else it gets `404 not_found`, as if the thread didn't exist. A foreign `orch` has only its participant rights.
- **Records:** a `thread` (id `t…`, project, subject, optional task record, qualified participants, open or closed) holds `message`s (id `m…`, project, qualified sender and recipient, kind `prompt | report | question | answer | note`, a body of at most 2,000 characters, an optional `reply_to`). An empty message recipient means all participants. A thread's task id resolves within the thread's project. A `cursor` per qualified reader and thread remembers what was read, so a new instance with the same name carries on from it.
- **Telemetry, not audit:** each write (a thread created, a message posted, a cursor moved, a thread closed) is logged as a `mail.*` event in the call log: ids, kind, body length, recipient and participants added, never the body. Nothing is written to the store inside the mail transaction, so the `event` table (below) can be dropped at any time.

## Events

- **The JSONL files are the source.** The CLI and the server append one event envelope per call, request and mail write to `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (see [call log](commands.md#call-log)).
- **The `event` table is a copy** (`database/schema/event.surql`, schemaless). Every 2 seconds a background reader loads new lines into it, keyed by the envelope's `id`, and records how far it has read each file in `event_offset` in the same transaction. Lines without `v` and `id` (from before the envelope) are skipped.
- **Never in the way:** the reader takes no lock a request needs, gives up a store call after 30 s, and retries a refused batch line by line.
- **Rebuild:** `POST /v1/events/reindex` (CLI: `specdev events reindex`) clears both tables and loads every file again, so dropping `event` loses nothing.
- **Delivery is pull-only:** `GET /v1/mail/inbox?wait=<secs>` is a long poll. The server asks the store again every second until something new arrives or the wait ends (at most 3,600 seconds); a shutdown ends it at once. `SPECDEV_SERVER_TIMEOUT_SECONDS` bounds `decide` only, never this route.

```sh
curl --unix-socket ~/.specdev/specdev-server.sock -H "specdev-root: $PWD" -H "specdev-agent: orch" \
  -H 'content-type: application/json' \
  -d '{"to":"coder","subject":"Unit 2","task":"k7f3","body":"implement unit 2"}' \
  http://localhost/v1/mail/send
curl --unix-socket ~/.specdev/specdev-server.sock -H "specdev-root: $PWD" -H "specdev-agent: coder" \
  "http://localhost/v1/mail/inbox?wait=30"
```

Without store settings the store-backed routes answer `503 store_unconfigured`; when the store cannot be reached they answer `502 store`.

## Socket

The server listens on `~/.specdev/specdev-server.sock` (`SPECDEV_HOME` moves `~/.specdev`; `SPECDEV_SERVER_SOCKET` sets the full path). A missing directory is created with mode 0700, and the socket gets mode 0600, so only your user can connect. There is no TCP port and no token.

- A second `serve` while one is running exits with "already running".
- A socket file left by a crashed server is removed at startup. A regular file at that path is never removed; the server exits with an error instead.
- Graceful shutdown removes the socket.

## Project identity

Callers send their working directory in the `specdev-root` header; the `specdev` CLI does this for you. The server serves only projects trusted with `specdev init`, which asks once per project and records the root in `~/.specdev/trusted.toml`; `specdev init -y` trusts without asking. `specdev init --slug <SLUG>` sets the stable stored-project slug; without it, the folder name is lowercased and normalized. A project is a git root (it contains `.git`); a directory inside a trusted root resolves to that root, and nested trusted roots resolve to the longest match.

The header must be an absolute path without `.` or `..` parts and is never rewritten. A path spelled through a symlink (`/tmp/x` for `/private/tmp/x`) must match the spelling `init` recorded. The server reads the trust file on every request and never writes it.

## API (v1)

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

- `GET /v1/status`: version, API generation, the decider (pinned model, whether it is configured, calls, last duration, last and total cost in USD, the last error), the pre-0.3 local-model shape for older CLIs, the decide queue, and, when the root header is sent, the resolved project or why there is none. It never fails on identity and stays responsive while a call runs.
- `GET /v1/health`: server version and uptime, plus the store state: `connected` with the SurrealDB version and round-trip milliseconds, `unconfigured`, or `error` with a message. Always answers 200; the CLI derives its exit status from the component states.
- `GET /v1/project`: the resolved trusted-root identity (`id` is the slug, plus `name` and `root`); needs the root header. This is not the stored project metadata record.
- `POST /v1/project/reset`: drops the project's code-stat cache, which rebuilds on the next request; needs the root header and returns the resolved identity.
- `GET /v1/projects`: every stored project, ordered by slug; needs the root header and ensures the caller's project record.
- `GET /v1/projects/{slug}`: one stored project by slug; needs the root header.
- `POST /v1/projects/{slug}/set` `{"name"?, "description"?, "status"?, "remote"?}`: patches stored metadata; `remote: null` clears it. Needs the root header and at least one field.
- `POST /v1/code/stats`: `{"paths": ["src", "build.rs"]}`; needs the root header. Paths are files or directories relative to the header's directory and must stay inside the project (no absolute paths, no `..`, no symlink escapes; a missing path is a 400). Directories are walked for `.rs` files, skipping `target/`, dot-directories, and symlinks. Returns `{"files": [{"path", "functions": [{"name", "line", "complexity", "nesting", "length"}], "parse_error"}]}`: raw metrics, no thresholds. A file that doesn't parse is a finding with `parse_error`, not a failure.
- `POST /v1/shutdown`: stops the server gracefully; requests in flight finish first.
- `POST /v1/decide`: a state string plus up to 8 boolean, choice, or score questions; returns per question `type`, probabilities, `top`, confidence, `legend` when the model supplies one, and a `score` for numeric options. The server maps `boolean` to the model's `noul`; answers stay probabilities, never generated text. Results are advisory; they do not authorize actions or change task state. Limits: 64 KiB body, 16 KiB state, 4 KiB instructions per question, 2 to 16 criteria.
- `POST /v1/mail/send` `{"to", "body", "kind"?, "thread"?, "subject"?, "task"?, "reply_to"?}`: needs the root and agent headers. Without `thread` it starts a thread (`subject` required, `task` optional) whose first message this is; with `thread` it posts into that thread and takes no `subject` or `task`. `to` is `name` or `name@slug`, or empty for all participants when posting; a new thread belongs to the recipient's project, and a new recipient joins an existing thread. Returns `{"id", "thread"}`.
- `GET /v1/mail/message/{id}`: the message, its thread, and the thread's message count; marks the message seen for the reader.
- `GET /v1/mail/thread/{id}`: the thread, its messages oldest first, and the ids the reader had not seen; marks the thread seen.
- `GET /v1/mail/inbox?wait=<secs>`: `{"threads": [{"thread", "unseen", "latest"}]}`, newest activity first; a long poll with `wait`.
- `POST /v1/mail/close` `{"thread"}`: closes the thread (its project's `orch` only) and returns it.
- `POST /v1/tasks` (a new draft: `title`, `kind`, optional `priority`, `risk`, `labels`, `parent`, `source`, `scope`, `body`) returns the task; `GET /v1/tasks?status=&kind=&priority=&label=&assignee=&updated_since=` returns `{"tasks"}`, newest change first. Every task route needs the root header; the agent header names the actor (`operator` without it).
- `GET /v1/tasks/{id}[?fields=a,b]`: `{"task", "links"}`, the task limited to the named fields when given.
- `POST /v1/tasks/{id}/set` `{"version", "patch"}`: patches task fields, including the complete Markdown `body`, and returns the task at its new version.
- `POST /v1/tasks/{id}/approve` `{"version", "note"}`: records a draft approval note and returns the updated task.
- `POST /v1/tasks/{id}/scope` `{"version", "add", "remove", "reason"}`: changes implementation scope with a recorded reason and returns the updated task.
- `POST /v1/tasks/{id}/move` `{"version", "status", "stage"?, "reason"?, "max_attempts"?, "baseline"?, "accept"?}`: makes one legal move and returns the task plus its `from` position. `reason` is required for blocked or dropped, `accept` for done, `max_attempts` caps a verify → fix repair, and `baseline` records files already changed when ready work starts.
- `POST /v1/tasks/{id}/link` `{"version", "to", "kind", "remove"?}`: adds or removes a directed link and returns the source task at its new version. Versioned task writes return 409 `conflict` with the current version on a stale write.
- `POST /v1/tasks/{id}/comment` `{"kind", "body"}` returns the timeline event; `GET /v1/tasks/{id}/events` returns `{"events"}`, oldest first.
- `POST /v1/events/reindex`: rebuilds the `event` table from the JSONL files and returns the counts loaded, skipped and failed.

Check it by hand with curl:

```sh
curl --unix-socket ~/.specdev/specdev-server.sock http://localhost/v1/status
curl --unix-socket ~/.specdev/specdev-server.sock http://localhost/v1/health
curl --unix-socket ~/.specdev/specdev-server.sock -H "specdev-root: $PWD" http://localhost/v1/project
curl --unix-socket ~/.specdev/specdev-server.sock -H 'content-type: application/json' \
  -d '{"state":"tests pass","questions":{"ready":{"type":"boolean","instructions":"Is it ready?"}}}' \
  http://localhost/v1/decide
```

## Cache

The server keeps its cache in plain in-memory maps. It starts empty on every start and writes nothing to disk or inside projects. Entries are keyed by project, so projects never see each other's data, even for the same relative paths. A project gets an entry the first time a request resolves it.

Code stats are cached per file and reused while the file's modification time and size are unchanged; a changed file is parsed again on the next request, and a deleted file leaves the cache when its directory is walked again. One refresh runs at a time, so concurrent requests parse a file once. Status reports project, file, and function counts, plus `parses`: the number of files parsed since the start, which stays the same when a request is served from the cache.

Metrics: cyclomatic complexity is 1 per function plus each `if`, `while`, `for`, match arm, `&&`, `||`, and `?`; closures count toward the enclosing function and nested functions get their own entry. Nesting is the deepest chain of if, loop, and match blocks. Length is the function item's line span.

## Decider and concurrency

Each request is its own connection, and the server handles many at once. One worker thread runs decisions, one call at a time, behind a bounded queue; the queue is also the rate guard for OpenRouter. Queue overflow is a retryable 503; expired or abandoned queued work is skipped. A running upstream call finishes normally and can delay shutdown.

An HTTP call is bounded by `SPECDEV_SERVER_TIMEOUT_SECONDS`. That deadline is the decide request's; the inbox long poll is bounded by its own `wait` and by shutdown. OpenRouter failures (bad key, rate limit, timeout, malformed reply) are a 502 `upstream` with the upstream status and a short body snippet; they do not stop the server. Every successful call logs `usage.cost` at `info`, and the running total is on `/v1/status`.

## Settings

- `OPENROUTER_API_KEY`: hosted Jev key. `.env` in the server's working directory and `~/.specdev/.env` are loaded at startup; a variable already in the environment wins.
- `SURREALDB_HOST`: remote SurrealDB `ws://` or `wss://` endpoint.
- `SURREALDB_NAMESPACE`, `SURREALDB_NAME`: namespace and database selected after sign-in.
- `SURREALDB_USER`, `SURREALDB_PASSWORD`: sign-in credentials, held only by the server.
- `SURREALDB_AUTH_LEVEL`: `root` (default), `namespace`, or `database`.
- `SPECDEV_SERVER_SOCKET`: socket path, default `$SPECDEV_HOME/specdev-server.sock`.
- `SPECDEV_SERVER_BIN` (read by the CLI): the server binary `specdev service start` runs.
- `SPECDEV_AGENT` (read by the CLI): the agent's name for `specdev task` and `specdev msg`, when `--as` is not given.
- `SPECDEV_SERVER_QUEUE_CAPACITY`: waiting decide requests, default `8` (1 to 1024).
- `SPECDEV_SERVER_TIMEOUT_SECONDS`: decide deadline, default `30` (1 to 3600); also the upstream HTTP timeout.
- `SPECDEV_SERVER_LOG`: stderr log filter, default `info`. Takes a level (`debug`) or a `target=level` list. `RUST_LOG` is ignored.
- `SPECDEV_CALL_LOG`: `0` turns off the call log.

At `info`, the log shows startup settings, whether a decider is configured, and one line per request with method, path, status, and time; decide lines add the question count, queue wait, call duration, `cost_usd`, and token counts. At `debug`, each decision answer's raw JSON is logged (the provider's answer only, never the request state or questions, the API key, or headers), so a shape drift from the documented reply can be diagnosed from `~/.specdev/logs/server.log`. Request content (state, questions), the API key, and the root header are never in this log.

The separate call log, `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (user-only), gets one `server.request` event per request: method, path, status, body size, outcome, error code and duration, with the CLI's `specdev-request` id so both sides of a call share it. Mail writes add `mail.*` events. Request bodies are not logged. The CLI writes its own events to the same files. See [call log](commands.md#call-log).

## From the CLI

The `specdev` CLI is always built with the service client: `specdev service start|stop` run and stop the server; `specdev service status` shows the server, decider, queue, the current project, and the cache; `specdev service health` checks the server and remote store; `specdev task` drives stored tasks; `specdev project list|show|set` manages stored project metadata; `specdev stats` reports code stats with hotspots flagged against the project's thresholds; `specdev decide` sends a JSON request from stdin and prints the answers as text, json, or toon; `specdev msg` reads and writes the mailbox; `specdev status` shows in one line whether the server is up. See [commands](commands.md#server-commands).

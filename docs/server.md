# Local server

`specdev-server` is optional and independent of the CLI's spec workflow. It serves the `specdev` CLI over HTTP + JSON on a Unix socket that only your user can open: Rust code stats, parsed with syn and cached per file, decisions from the hosted Jev model on OpenRouter with the API key held only by the server, the agents' mailbox in the remote SurrealDB task store, and health for that store.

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

Sync makes the database match the files and deletes every definition that is missing from them, so the namespace and database must be specdev's alone; check with `--dry-run` first. The server does not need a restart afterwards: it only sends queries.

`GET /v1/health` performs a real health and version round trip. `specdev service health` prints the server and store on separate lines and exits non-zero unless the store is connected.

## Tasks

Tasks stored in the store (`database/schema/task.surql`): the `task` table with the fields of a task, its 4-character id unique per project, and a `version`; `task_event`, the timeline of each task (created, set, transition, comment, report, review, approval, remark), which replaces the Markdown `## Log` and report sections; and `task_link`, directed links (blocks, relates, duplicates) between tasks of one project. Every write goes through one repository (`crates/server/src/task.rs`); a change names the version it read, and a stale one gets `conflict` with the current version, so two agents never overwrite each other silently. Each write also logs a `task.*` telemetry event with ids, versions and sizes, never text. The CLI side is `specdev issue` (see [commands](commands.md#issues-tasks-in-the-store)).

## Mailbox

Threads are the mailboxes: the orchestrator starts a thread with a worker (or posts into one), a worker reads the message and its thread and replies, and the orchestrator's inbox lists the threads with news. Messages live in the store, so nothing depends on a file an agent is editing or on a report on disk. The CLI side is `specdev msg` (see [commands](commands.md#mailbox)).

- **Who is calling:** the `specdev-agent` header carries the agent's name (`[a-z0-9-]{1,32}`); the CLI sends it from `--as` or `SPECDEV_AGENT`. A missing or invalid name is a 400. This is coordination, not security: anyone who can reach the socket may use any name.
- **Rights:** `orch` reads and writes every thread of the project and is the only one who closes threads. Any other name reads and writes only the threads it participates in; for anything else it gets `404 not_found`, as if the thread didn't exist.
- **Records:** a `thread` (id `t…`, subject, optional task reference, participants, open or closed) holds `message`s (id `m…`, sender, a recipient or everyone, kind `prompt | report | question | answer | note`, a body of at most 2,000 characters, an optional `reply_to`). Ids are six characters. A `cursor` per reader and thread remembers what was read, so a new instance with the same name carries on from it.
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
  -d '{"to":"coder","subject":"Unit 2","task":"task-store/2","body":"implement unit 2"}' \
  http://localhost/v1/mail/send
curl --unix-socket ~/.specdev/specdev-server.sock -H "specdev-root: $PWD" -H "specdev-agent: coder" \
  "http://localhost/v1/mail/inbox?wait=30"
```

Without store settings the mail routes answer `503 store_unconfigured`; when the store cannot be reached they answer `502 store`.

## Socket

The server listens on `~/.specdev/specdev-server.sock` (`SPECDEV_HOME` moves `~/.specdev`; `SPECDEV_SERVER_SOCKET` sets the full path). A missing directory is created with mode 0700, and the socket gets mode 0600, so only your user can connect. There is no TCP port and no token.

- A second `serve` while one is running exits with "already running".
- A socket file left by a crashed server is removed at startup. A regular file at that path is never removed; the server exits with an error instead.
- Graceful shutdown removes the socket.

## Project identity

Callers send their working directory in the `specdev-root` header; the `specdev` CLI does this for you. The server serves only projects trusted with `specdev init`, which asks once per project and records the root in `~/.specdev/trusted.toml`; `specdev init -y` trusts without asking. A project is a git root (it contains `.git`); a directory inside a trusted root resolves to that root, and nested trusted roots resolve to the longest match.

The header must be an absolute path without `.` or `..` parts and is never rewritten. A path spelled through a symlink (`/tmp/x` for `/private/tmp/x`) must match the spelling `init` recorded. The server reads the trust file on every request and never writes it.

## API (v1)

Every error is an HTTP status plus `{"error": {"code": "...", "message": "..."}}`:

- 400 `bad_request`: malformed JSON, header, or path.
- 403 `untrusted`: the header names no trusted project. 403 `forbidden`: the agent sees the thread but may not close it (`close` is for `orch`).
- 404 `not_found`: unknown route; the CLI and server versions may not match. Also a mail thread or message that doesn't exist or that the caller may not see.
- 422 `invalid_request`: the body breaks a limit or rule (a message over 2,000 characters, a closed thread).
- 500 `internal`: a code refresh or the decision worker failed.
- 502 `upstream`: OpenRouter refused or failed the call; the message has its status and body snippet. 502 `store`: the remote task store refused or failed a mail request.
- 503 `busy` (with `Retry-After`): the decide queue is full. 503 `decider_unconfigured`: the server has no `OPENROUTER_API_KEY`. 503 `store_unconfigured`: no `SURREALDB_*` settings, so there is no store for the mail routes.
- 504 `deadline`: the request waited past the server deadline.

Routes:

- `GET /v1/status`: version, API generation, the decider (pinned model, whether it is configured, calls, last duration, last and total cost in USD, the last error), the pre-0.3 local-model shape for older CLIs, the decide queue, and, when the root header is sent, the resolved project or why there is none. It never fails on identity and stays responsive while a call runs.
- `GET /v1/health`: server version and uptime, plus the store state: `connected` with the SurrealDB version and round-trip milliseconds, `unconfigured`, or `error` with a message. Always answers 200; the CLI derives its exit status from the component states.
- `GET /v1/project`: the resolved project (id, name, root); needs the root header.
- `POST /v1/project/reset`: drops the project's cache, which rebuilds on the next request; needs the root header and returns the project.
- `POST /v1/code/stats`: `{"paths": ["src", "build.rs"]}`; needs the root header. Paths are files or directories relative to the header's directory and must stay inside the project (no absolute paths, no `..`, no symlink escapes; a missing path is a 400). Directories are walked for `.rs` files, skipping `target/`, dot-directories, and symlinks. Returns `{"files": [{"path", "functions": [{"name", "line", "complexity", "nesting", "length"}], "parse_error"}]}`: raw metrics, no thresholds. A file that doesn't parse is a finding with `parse_error`, not a failure.
- `POST /v1/shutdown`: stops the server gracefully; requests in flight finish first.
- `POST /v1/decide`: a state string plus up to 8 boolean, choice, or score questions; returns per question `type`, probabilities, `top`, confidence, `legend` when the model supplies one, and a `score` for numeric options. The server maps `boolean` to the model's `noul`; answers stay probabilities, never generated text. Results are advisory; they do not authorize actions or change task state. Limits: 64 KiB body, 16 KiB state, 4 KiB instructions per question, 2 to 16 criteria.
- `POST /v1/mail/send` `{"to", "body", "kind"?, "thread"?, "subject"?, "task"?, "reply_to"?}`: needs the root and agent headers. Without `thread` it starts a thread (`subject` required, `task` optional) whose first message this is; with `thread` it posts into that thread and takes no `subject` or `task`. `to` is a name that joins the participants, or an empty string for everyone. Returns `{"id", "thread"}`.
- `GET /v1/mail/message/{id}`: the message, its thread, and the thread's message count; marks the message seen for the reader.
- `GET /v1/mail/thread/{id}`: the thread, its messages oldest first, and the ids the reader had not seen; marks the thread seen.
- `GET /v1/mail/inbox?wait=<secs>`: `{"threads": [{"thread", "unseen", "latest"}]}`, newest activity first; a long poll with `wait`.
- `POST /v1/mail/close` `{"thread"}`: closes the thread (`orch` only) and returns it.
- `POST /v1/tasks` (a new task: `title`, `kind`, optional `priority`, `risk`, `labels`, `parent`, `source`, `scope`, `goal`, `plan`, `acceptance`) returns the task; `GET /v1/tasks?status=&kind=&priority=&label=&assignee=&updated_since=` returns `{"tasks"}`, newest change first. Every task route needs the root header; the agent header names the actor (`operator` without it).
- `GET /v1/tasks/{id}[?fields=a,b]`: `{"task", "links"}`, the task limited to the named fields when given.
- `POST /v1/tasks/{id}/set` `{"version", "patch"}`, `POST /v1/tasks/{id}/move` `{"version", "status", "stage"?}`, `POST /v1/tasks/{id}/link` `{"version", "to", "kind", "remove"?}`: each returns the task at its new version, or 409 `conflict` with `current version <n>` in the message.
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
- `SPECDEV_AGENT` (read by the CLI): the agent's name for `specdev msg`, when `--as` is not given.
- `SPECDEV_SERVER_QUEUE_CAPACITY`: waiting decide requests, default `8` (1 to 1024).
- `SPECDEV_SERVER_TIMEOUT_SECONDS`: decide deadline, default `30` (1 to 3600); also the upstream HTTP timeout.
- `SPECDEV_SERVER_LOG`: stderr log filter, default `info`. Takes a level (`debug`) or a `target=level` list. `RUST_LOG` is ignored.
- `SPECDEV_CALL_LOG`: `0` turns off the call log.

At `info`, the log shows startup settings, whether a decider is configured, and one line per request with method, path, status, and time; decide lines add the question count, queue wait, call duration, `cost_usd`, and token counts. At `debug`, each decision answer's raw JSON is logged (the provider's answer only, never the request state or questions, the API key, or headers), so a shape drift from the documented reply can be diagnosed from `~/.specdev/logs/server.log`. Request content (state, questions), the API key, and the root header are never in this log.

The separate call log, `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (user-only), gets one `server.request` event per request: method, path, status, body size, outcome, error code and duration, with the CLI's `specdev-request` id so both sides of a call share it. Mail writes add `mail.*` events. Request bodies are not logged. The CLI writes its own events to the same files. See [call log](commands.md#call-log).

## From the CLI

The `specdev` CLI is always built with the service client: `specdev service start|stop` run and stop the server; `specdev service status` shows the server, decider, queue, the current project, and the cache; `specdev service health` checks the server and remote store; `specdev stats` reports code stats with hotspots flagged against the project's thresholds; `specdev decide` sends a JSON request from stdin and prints the answers as text, json, or toon; `specdev msg` reads and writes the mailbox; `specdev status` shows in one line whether the server is up. See [commands](commands.md#server-commands).

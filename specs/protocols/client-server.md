# Client-server protocol

How the `specdev` CLI (and the TUI inside it) talks to `specdev-server`, as built on 2026-12-17. The shared types, route constants and header names live in `crates/api` (`specdev_api::routes`, `specdev_api::*_HEADER`, `specdev_api::calllog`). Every route's fields and examples are in `docs/server.md`, "API"; this spec holds the rules every call follows.

## Decided

- The CLI is the only client of the server for agents, the operator and the TUI. The assistant's MCP server (`specs/assistant.md`) would be a separate client with a narrow view.
- HTTP/1.1 and JSON over a user-only Unix socket, as Docker and Tailscale do. No TCP port for now; a shared or remote server would need TCP plus a token.
- **Offline is an error** (operator 2026-12-17). When the server or the store can't be reached, a state command fails with a clear error and changes nothing. There is no local queue and no later sync.

## Transport

- HTTP/1.1 with JSON bodies, over a Unix socket: `$SPECDEV_HOME/specdev-server.sock` (default `~/.specdev/`), or `SPECDEV_SERVER_SOCKET`. Directory 0700, socket 0600: only the user's own processes can connect. No TCP port, no token.
- One request per connection: the client sends `Connection: close`, reads the whole reply, and closes. Calls run concurrently on the server.
- The client is std-only (`src/service/client.rs`, `Client`), with a 90 s read and write timeout by default (`Client::with_timeout` changes it, for example for the inbox long poll).
- A missing socket or a refused connection is reported as "specdev-server is not running (no server at …); start it with `specdev service start`". Nothing starts the server on demand.

## Headers

Every request carries:
- `specdev-root`: the caller's project root, an absolute path without `.` or `..`. It names the project; see "Projects and trust".
- `specdev-session`: the session the call belongs to, for the call log (`SPECDEV_SESSION`, else the project root).
- `specdev-request`: the CLI call's id, so the server's events join the CLI call that caused them.
- `Content-Type: application/json` and `Content-Length` on a POST.

Some requests also carry:
- `specdev-agent`: the caller's name (`[a-z0-9-]{1,32}`), from `--as` or `SPECDEV_AGENT`; the TUI's mail screen sends `tui`. The mail routes require it, and the task routes record it as the actor. It's coordination, not security: anyone who can reach the socket can use any name.

## Projects and trust

- The server serves only roots the user trusted with `specdev init`, recorded in `~/.specdev/trusted.toml`. The server reads that file on every request and never writes it.
- The longest trusted root that contains `specdev-root` wins; the project slug is that folder's name. An untrusted root gets 403.
- Paths in bodies and replies are relative to the caller's directory and must stay inside the root: absolute paths, `..` and symlink escapes get 400.
- A project's data never crosses into another project, except mail sent to a qualified address (`orch@other-slug`).

## Routes

No version prefix. The families (constants in `specdev_api::routes`):
- **Server:** `GET /status`, `GET /health`, `POST /shutdown`.
- **Project:** `GET /project`, `POST /project/reset`, and `/projects`, `/projects/{slug}`, `/projects/{slug}/set`, `/projects/{slug}/rename`.
- **Code and decide:** `POST /code/stats` (raw per-function metrics; the CLI applies thresholds), `POST /decide`.
- **Tasks:** `/tasks` (create, list), `/tasks/{id}`, and per task `set`, `approve`, `move`, `scope`, `comment`, `link`, `events`, `files`, `delete`; plus `GET /tasks/conflicts`.
- **Mail:**
  - `POST /mail/send`;
  - `GET /mail/inbox` (long poll with `?wait=<secs>`, at most 3,600);
  - `GET /mail/thread/{id}` and `GET /mail/message/{id}` (reading moves the reader's cursor);
  - `POST /mail/close`;
  - the read-only watch routes `GET /mail/threads` and `GET /mail/threads/{id}`.
- **Events and backup:** `POST /events/reindex`, `/export`, `/import`.

## Replies and errors

- Success is 200 with a JSON body typed in `specdev-api`.
- Failure is `{"error": {"code": "...", "message": "..."}}`, with:
  - 400 bad request, bad header or bad path;
  - 403 untrusted root;
  - 404 not found (a mail thread the caller can't see is also 404);
  - 409 `conflict`, a stale version, with the current one;
  - 422 validation;
  - 502 `upstream`, when the hosted decider failed;
  - 503 `busy` (with `Retry-After`) or no decider configured;
  - 504 deadline.
- The CLI prints the server's message and code. A reply without the error shape is reported as "specdev-server answered HTTP <status> to <path>".

## Retries and timeouts

- The CLI retries only 503 `busy` (the full decide queue), up to 10 times, 1 s apart. Other 503s, like no decider, aren't retried.
- `SPECDEV_SERVER_TIMEOUT_SECONDS` bounds a decide call on the server. The inbox long poll is bounded by its `wait` and by shutdown.
- A timeout on the client side is an error that names the timeout; the server may still finish the call.

## Writes and concurrency

- **Optimistic versions:** every task write names the version it read; a stale one gets 409 with the current version, so two agents never overwrite each other silently. The CLI exposes it as `--version`.
- **Server-side rules:** the server refuses illegal moves and enforces the start rules (`max_in_progress`, file overlap, owner claim) in the move's transaction. Body gates (ticked boxes, remarks, `## Review`) are checked by the CLI before it sends a move (`src/gate.rs`). Details in `specs/tasks.md`.
- **The file graph** is sent by the CLI (`POST /tasks/{id}/files`), since the server can't see the repository.
- **Mail reads** through `/mail/thread` move a seen cursor; the watch routes never write.

## Mail

- **Model:** like email. Addresses are `name@project`, and a bare name means this project. Conversations are threads with participants, and each message has a kind: prompt, report, question, answer or note.
- **Caller:** the `specdev-agent` header (the CLI's `--as`, the TUI's `tui`). The mail routes refuse a call without it.
- **Rights:** `orch` reads and writes every thread of its project and closes them. Any other name sees only the threads it is in.
- **Delivery:** pull only. Each reader has a seen cursor per thread, and `msg inbox --wait` long-polls.
- **Watch routes:** read-only. The TUI's mail screen uses them as `tui`. They mark nothing seen and create no cursor.
- **Limits:** a body is at most 2,000 characters, a subject at most 200.
- **Next:** a global `assistant` address and retry-safe sends (`specs/assistant.md`).

## Versioning

- The CLI and the server are released together, so routes stay unversioned.
- A breaking change moves to `/v2`.
- An unknown route answers "no such route", which tells the CLI the server is too old or too new.
- `status` and `health` carry `stale: true` once the server's binary changed on disk since it started, so the CLI can say "restart the server".

## Logging

- Both sides log every call as an event, carrying the session and request headers so the CLI's and the server's lines join. The format is in `specs/protocols/events.md`.

## Open questions

- Whether watch reads should be logged on every poll (the TUI polls every 5 s; noted on task mtbv).
- A pluggable decider endpoint changes `POST /decide`'s backend, not this protocol (task o5is).

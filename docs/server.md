# Local server

`specdev-server` is optional and independent of the CLI's spec workflow. It keeps the TinyJev decision model loaded and serves it to the `specdev` CLI over HTTP + JSON on a Unix socket that only your user can open. Code stats, outline, and graph queries move here next.

## Install and start

From a repository checkout, install the CPU build:

```sh
cargo install --path crates/server
specdev-server prepare
specdev-server serve
```

`prepare` explicitly downloads the model assets into the Hugging Face cache. Set `HF_HOME` to choose another cache root. Starting the server and calling it never download weights.

For Metal on macOS, install with the feature and select the device at startup:

```sh
cargo install --path crates/server --features decide-metal
specdev-server prepare
env SPECDEV_SERVER_DEVICE=metal specdev-server serve
```

These commands work in fish and POSIX shells. CPU is the default. Run in the foreground and stop with Ctrl-C; SIGTERM also shuts the server down gracefully. Reinstalling the binary does not delete cached model assets.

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
- 403 `untrusted`: the header names no trusted project.
- 404 `not_found`: unknown route; the CLI and server versions may not match.
- 422 `invalid_request`: the body breaks a limit or rule.
- 500 `internal`: inference failed on a loaded model.
- 503 `busy` (with `Retry-After`): the decide queue is full. 503 `model_unavailable`: the model is absent or failed to load. 503 `storage_unavailable`: the cache failed to open.
- 504 `deadline`: the request waited past the server deadline.

Routes:

- `GET /v1/status`: version, API generation, model state (`absent`, `loading`, `ready`, `failed`), device, load count, timings, the decide queue, and, when the root header is sent, the resolved project or why there is none. It never fails on identity and stays responsive during loading and inference.
- `GET /v1/project`: the resolved project (id, name, root); needs the root header.
- `POST /v1/project/reset`: drops the project's cached rows, which rebuild on the next request; needs the root header and returns the project.
- `POST /v1/decide`: a state string plus up to 8 boolean, choice, or score questions; returns probabilities, the top answer, confidence, and a score for numeric options. Results are advisory; they do not authorize actions or change task state. Limits: 64 KiB body, 16 KiB state, 4 KiB instructions per question, 2 to 16 criteria.

Check it by hand with curl:

```sh
curl --unix-socket ~/.specdev/specdev-server.sock http://localhost/v1/status
curl --unix-socket ~/.specdev/specdev-server.sock -H "specdev-root: $PWD" http://localhost/v1/project
curl --unix-socket ~/.specdev/specdev-server.sock -H 'content-type: application/json' \
  -d '{"state":"tests pass","questions":{"ready":{"type":"boolean","instructions":"Is it ready?"}}}' \
  http://localhost/v1/decide
```

## Cache

The server keeps a cache in an in-memory SurrealDB (4.0.1, `kv-mem`). It starts empty on every start and writes nothing to disk or inside projects. Every row carries its project id, so projects never see each other's rows, even for the same relative paths. A project gets a row the first time a request resolves it. Status reports the engine, schema version, and project, file, and item counts; if the cache fails to open, the server keeps serving, status shows the error, and cache-backed routes answer 503 `storage_unavailable`. File and code rows arrive with the code index.

## Model loading and concurrency

`serve` loads cached weights at startup by default, in the background: the socket accepts requests right away, status reports `loading` until the load finishes, and decisions wait for it. With `SPECDEV_SERVER_PRELOAD=0` weights load on the first decision instead, and `absent` means unloaded, not that files are missing. A failed load reports its error and is retried on the next decision; run `prepare` if cached assets are missing.

Each request is its own connection, and the server handles many at once. One worker thread runs inference, one job at a time, behind a bounded queue. Queue overflow is a retryable 503; expired or abandoned queued work is skipped. Running device operations finish normally and can delay shutdown.

## Settings

- `SPECDEV_SERVER_SOCKET`: socket path, default `$SPECDEV_HOME/specdev-server.sock`.
- `SPECDEV_SERVER_DEVICE`: `cpu` (default) or `metal`; Metal requires the build feature above.
- `SPECDEV_SERVER_PRELOAD`: `1` (default) loads cached weights at startup; `0` defers loading to the first decision.
- `SPECDEV_SERVER_QUEUE_CAPACITY`: waiting decide requests, default `8` (1 to 1024).
- `SPECDEV_SERVER_TIMEOUT_SECONDS`: decide deadline, default `30` (1 to 3600).
- `SPECDEV_SERVER_LOG`: stderr log filter, default `info`. Takes a level (`debug`) or a `target=level` list. `RUST_LOG` is ignored.
- `SPECDEV_CALL_LOG`: `0` turns off the call log.
- `HF_HOME`: model cache root.

At `info`, the log shows startup settings, model load start, finish, and failure, and one line per request with method, path, status, and time; decide lines add the question count and queue and inference times. Request content (state, questions) and the root header are never in this log.

The separate call log, `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (user-only), gets one line per request with the full request body, status, duration, session (`specdev-session` header, else the root header), and the error message of failed requests. The CLI writes its own lines to the same files. See [call log](commands.md#call-log).

## From the CLI

The `specdev` CLI (default `service` feature) is the client: `specdev service status` shows the server, model, queue, and the current project; `specdev decide` sends a JSON request from stdin and prints the answers as text, json, or toon. See [commands](commands.md#server-commands).

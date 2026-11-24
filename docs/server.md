# Local server

`specdev-server` is optional and independent of the CLI's spec workflow. It serves the `specdev` CLI over HTTP + JSON on a Unix socket that only your user can open: Rust code stats, parsed with syn and cached per file, and decisions from the hosted Jev model on OpenRouter, with the API key held only by the server.

## Install and start

```sh
cargo install specdev-server      # or, from a checkout: cargo install --path crates/server
printf 'OPENROUTER_API_KEY=...\n' > .env   # in the directory you start the server from
specdev service start
specdev service status
specdev service stop
```

`specdev service start` runs `specdev-server serve` in the background, detached from your terminal, and waits until it answers. The server's output goes to `~/.specdev/logs/server.log`. It looks for the binary in `SPECDEV_SERVER_BIN`, then next to `specdev`, then on `PATH`. `specdev service stop` asks the server to shut down and waits until the socket is gone. The server does not start at login; there is no launchd or systemd unit yet.

To run it in the foreground instead, use `specdev-server serve` and stop it with Ctrl-C; SIGTERM also shuts it down gracefully.

There is no local model and nothing to download. Code stats and every other route work without a key; only `decide` needs one.

## Decider and key

`serve` loads `.env` from its working directory at startup (the directory `specdev service start` ran in), then reads `OPENROUTER_API_KEY`. A variable already in the environment wins over `.env`. The key stays in the server process: the CLI never sees it, and every decision goes through the socket.

With no key, `/v1/status` reports `decider.configured: false` and `decide` returns `decider_unconfigured`; the rest of the server works. Set the key and restart to enable decisions. The model is pinned to `typesafe/jev-1.14`; the `-latest` alias is not used.

Decision support is **experimental**. Results are probabilities and confidence, advisory only: they never approve, block, or change a task, and we are still finding the places where decisions fit into the workflow.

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
- 500 `internal`: a code refresh or the decision worker failed.
- 502 `upstream`: OpenRouter refused or failed the call; the message has its status and body snippet.
- 503 `busy` (with `Retry-After`): the decide queue is full. 503 `decider_unconfigured`: the server has no `OPENROUTER_API_KEY`.
- 504 `deadline`: the request waited past the server deadline.

Routes:

- `GET /v1/status`: version, API generation, the decider (pinned model, whether it is configured, calls, last duration, last and total cost in USD, the last error), the pre-0.3 local-model shape for older CLIs, the decide queue, and, when the root header is sent, the resolved project or why there is none. It never fails on identity and stays responsive while a call runs.
- `GET /v1/project`: the resolved project (id, name, root); needs the root header.
- `POST /v1/project/reset`: drops the project's cache, which rebuilds on the next request; needs the root header and returns the project.
- `POST /v1/code/stats`: `{"paths": ["src", "build.rs"]}`; needs the root header. Paths are files or directories relative to the header's directory and must stay inside the project (no absolute paths, no `..`, no symlink escapes; a missing path is a 400). Directories are walked for `.rs` files, skipping `target/`, dot-directories, and symlinks. Returns `{"files": [{"path", "functions": [{"name", "line", "complexity", "nesting", "length"}], "parse_error"}]}`: raw metrics, no thresholds. A file that doesn't parse is a finding with `parse_error`, not a failure.
- `POST /v1/shutdown`: stops the server gracefully; requests in flight finish first.
- `POST /v1/decide`: a state string plus up to 8 boolean, choice, or score questions; returns per question `type`, probabilities, `top`, confidence, `legend` when the model supplies one, and a `score` for numeric options. The server maps `boolean` to the model's `noul`; answers stay probabilities, never generated text. Results are advisory; they do not authorize actions or change task state. Limits: 64 KiB body, 16 KiB state, 4 KiB instructions per question, 2 to 16 criteria.

Check it by hand with curl:

```sh
curl --unix-socket ~/.specdev/specdev-server.sock http://localhost/v1/status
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

An HTTP call is bounded by `SPECDEV_SERVER_TIMEOUT_SECONDS`. OpenRouter failures (bad key, rate limit, timeout, malformed reply) are a 502 `upstream` with the upstream status and a short body snippet; they do not stop the server. Every successful call logs `usage.cost` at `info`, and the running total is on `/v1/status`.

## Settings

- `OPENROUTER_API_KEY`: hosted Jev key. `.env` in the server's working directory is loaded at startup; a variable already in the environment wins.
- `SPECDEV_SERVER_SOCKET`: socket path, default `$SPECDEV_HOME/specdev-server.sock`.
- `SPECDEV_SERVER_BIN` (read by the CLI): the server binary `specdev service start` runs.
- `SPECDEV_SERVER_QUEUE_CAPACITY`: waiting decide requests, default `8` (1 to 1024).
- `SPECDEV_SERVER_TIMEOUT_SECONDS`: decide deadline, default `30` (1 to 3600); also the upstream HTTP timeout.
- `SPECDEV_SERVER_LOG`: stderr log filter, default `info`. Takes a level (`debug`) or a `target=level` list. `RUST_LOG` is ignored.
- `SPECDEV_CALL_LOG`: `0` turns off the call log.

At `info`, the log shows startup settings, whether a decider is configured, and one line per request with method, path, status, and time; decide lines add the question count, queue wait, call duration, `cost_usd`, and token counts. At `debug`, each decision answer's raw JSON is logged (the provider's answer only, never the request state or questions, the API key, or headers), so a shape drift from the documented reply can be diagnosed from `~/.specdev/logs/server.log`. Request content (state, questions), the API key, and the root header are never in this log.

The separate call log, `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (user-only), gets one line per request with the full request body, status, duration, session (`specdev-session` header, else the root header), and the error message of failed requests. The CLI writes its own lines to the same files. See [call log](commands.md#call-log).

## From the CLI

The `specdev` CLI (default `service` feature) is the client: `specdev service start|stop` run and stop the server; `specdev service status` shows the server, decider, queue, the current project, and the cache; `specdev stats` reports code stats with hotspots flagged against the project's thresholds; `specdev decide` sends a JSON request from stdin and prints the answers as text, json, or toon. `specdev status` shows in one line whether the server is up. See [commands](commands.md#server-commands).

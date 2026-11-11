---
id: 0039-service-protocol-research
status: done
scope: [specs/tasks/0039-service-protocol-research.md, specs/binaries.md, specs/ideas.md]
created: 2026-11-10
source: User 2026-11-10: drop MCP-first; specdev CLI calls a local service for heavy work (stats, SurrealDB cache, AST, call graph, TinyJev); research the protocol first
---
# Task: service protocol research

## Plan

- [x] List what the service serves, with the request and response shape for each: code stats, cached stats, outline/AST queries, name-based call graph (syntax only, labeled approximate), TinyJev decide. Note payload sizes and latency needs.
- [x] Compare transports on the same criteria (new CLI dependencies, local security, long and concurrent requests, versioning, debugging with plain tools, macOS + Linux): Unix socket with JSON, localhost HTTP with JSON (axum is already in the server), and keeping MCP. Proposed default: Unix socket with JSON, open for review.
- [x] Lifecycle: who starts the service (launchd, systemd, `brew services`; never the CLI), what the CLI prints when the service is absent, stale socket, version mismatch after an upgrade.
- [x] Project identity: the CLI resolves the root (reuse `crates/cli/src/vcs.rs` and `trust.rs`) and sends it; the server re-checks `~/.specdev/trusted.toml`. Decide what stays of 0035's `X-Specdev-Root` header.
- [x] MCP's future: freeze it as an optional adapter or drop it. Decide which parts of `crates/mcp/src/decide.rs`, `project.rs`, and `server.rs` move into a core that doesn't depend on the transport.
- [x] Measure round-trip latency only if the choice depends on it.
- [x] Deliver a recommendation and the follow-up drafts for the operator: the transport implementation task, and revisions of 0028, 0029, 0030, 0036, and 0037 for the chosen protocol; 0040 removes MCP after the transport lands. Update `specs/binaries.md` only after agreement.

## Acceptance

- [x] `specdev fmt specs/tasks/0039-service-protocol-research.md --check`
- [x] `specdev check`

## Manual checks

- [x] Operator reviews the recommendation and picks the protocol. — user: "ok, let's go http over unix socket"

## Findings

Transport comparison, first pass 2026-11-10 (desk research, nothing measured). Today the server runs axum 0.8.9 + tokio 1.54 + hyper 1.12 + rmcp 3.8 on 127.0.0.1; the CLI has no network or async dependency.

- **Reliability.** A Unix domain socket in stream mode is ordered and lossless and never leaves the kernel, so a plain socket is reliable. The failure modes are the same for every option: service not running, restart mid-request, a hung request. Every option needs connect and read timeouts, a version field, and clear CLI errors; no library removes that work.
- **Plain Unix socket, one JSON object per line.** CLI: std `UnixStream` + `serde_json`, which it already has. Server: tokio `UnixListener`. Socket file mode 0600 limits it to the user, which is safer than an open localhost port. Debug with `socat`. Framing, error shape, and versioning are ours to define.
- **JSON-RPC 2.0 over the same socket.** The plain socket plus a standard envelope: request ids, method names, standard error codes. Same dependencies. Gives a known contract instead of an invented one; it's also the message format MCP uses, so existing request and result types carry over.
- **HTTP/1.1 over a Unix socket.** The server keeps axum: axum ships a `unix-domain-socket` example, and the `axum-listener` crate wraps a Unix listener for `axum::serve`. Debug with `curl --unix-socket`. The CLI hand-writes a minimal HTTP request over std `UnixStream` or adds a client crate; HTTP brings status codes and headers we don't need.
- **ZeroMQ.** `zmq` binds the C libzmq (a C dependency, against the minimal-dependency rule). The pure-Rust `zeromq` (zmq.rs, 0.6) says it doesn't implement the full feature set and older releases carry "do not use in production"; `rzmq` is a beta, tokio-based alternative. ZeroMQ's strengths are pub/sub, fan-out, and automatic reconnect across many peers. A one-shot CLI request needs none of these, and a REQ socket waits silently when the service is down unless timeouts are added anyway. Not recommended.
- **tarpc (0.37).** serde-typed Rust RPC with a Unix transport behind its `serde-transport` and `unix` features. It pulls tokio and tokio-serde into the CLI, and the wire format is tied to Rust and tarpc versions.
- **gRPC via tonic.** Strong schemas and streaming, but heavy dependencies, protobuf code generation, and tokio in the CLI. Too much for a local CLI.
- **Others.** varlink is JSON over a Unix socket, close to JSON-RPC, but its Rust crate is niche. nng is C bindings, with the same issue as zmq. iceoryx2 is zero-copy shared memory for high-rate data, not request/response.
- **First recommendation.** JSON-RPC 2.0 over a Unix socket, with HTTP over a Unix socket as runner-up. Superseded by the decision below.
- **Common practice.** Docker (`docker` → `dockerd`, REST over `/var/run/docker.sock`) and Tailscale (`tailscale` → `tailscaled`, LocalAPI paths like `/localapi/v0/whois` over a Unix socket, callable with `curl --unix-socket`) both use HTTP + JSON over a Unix socket. systemd moves new APIs to varlink mainly for brokerless early boot, which doesn't apply here. Larger daemons (NetBird, Trident, containerd) use gRPC over a Unix socket.

## Decision

Operator 2026-11-10: HTTP/1.1 + JSON over a Unix socket, served by axum. Chosen as simple but expandable: versioned paths, status codes, headers for the project root, streaming later if needed, and the same API could move to TCP with auth for a remote service.

- **Services (v1).** `GET /v1/status`; `POST /v1/decide` (today's request and answer shapes); `POST /v1/code/stats`, `/v1/code/outline`, `/v1/code/graph` (name-based, `approximate: true`); `POST /v1/project/reset`. Errors are `{error: {code, message}}` with 400, 403, 422, 503 (busy with `Retry-After`, or model absent), and 504.
- **Binary and socket.** `crates/mcp` becomes `crates/server`, binary `specdev-server`. Socket `$SPECDEV_HOME/specdev-server.sock` (default `~/.specdev/`), directory 0700, socket 0600. A live socket at start means "already running"; a dead one is removed; shutdown removes it.
- **Lifecycle.** The operator starts the server (`specdev-server serve`, later launchd, systemd, or `brew services` via 0036). The CLI never starts it; when the socket is missing or refuses, the CLI errors with the start command. API breaks move to `/v2`; an unknown route tells the CLI the server is too old or too new.
- **Identity.** The CLI sends `$PWD` in a `specdev-root` header. The server keeps the trust check: the longest trusted root in `~/.specdev/trusted.toml` containing it (0035's rule). Paths in requests and responses are relative to that root; absolute paths, `..`, and symlink escapes are rejected.
- **Client.** The CLI's `service` feature (default on) adds the service commands with a std-only HTTP client. The syn engine moves to the server; the CLI drops syn.
- **Concurrency.** Each CLI call is one connection; axum serves them concurrently. Code refresh is single-flight per project. TinyJev keeps one worker thread and a bounded queue.
- **MCP.** Dropped (0040). Kept as service code: `decide.rs`, the worker and queue, project resolution (moved to a shared `specdev-api` crate with the v1 types).
- **Storage.** SurrealDB 4.0.1 in memory (`kv-mem`) as a rebuildable cache (0028).
- **Not measured.** Round-trip latency doesn't affect the choice: socket overhead is far below TinyJev inference (about 70 ms warm).

Follow-up tasks, approved 2026-11-10: 0040 server on the socket, 0041 CLI client, 0028 in-memory storage, 0029 code index, 0033 CLI `stats` via the service. Later: 0036 background service, 0037 spec index, 0030 memory.

Sources: [zmq.rs README](https://docs.rs/crate/zeromq/0.6.0/source/README.md), [rzmq](https://docs.rs/crate/rzmq/0.5.23), [axum Unix socket example](https://axum.code-maven.com/unix-domain-socket), [axum-listener](https://docs.rs/axum-listener), [tarpc 0.37 Unix transport test](https://docs.rs/crate/tarpc/latest/source/tests/service_functional.rs), [Tailscale LocalAPI client](https://pkg.go.dev/tailscale.com@v1.24.2/client/tailscale), [Tailscale LocalAPI with curl](https://hn.jakechampion.name/reader/https://dorianmonnier.fr/posts/2024-12-26-tailscale-localapi), [systemd and varlink](https://www.phoronix.com/news/Systemd-Varlink-D-Bus-Future), [NetBird gRPC socket](https://docs.netbird.io/client/grpc-socket).

## Context

Agreed 2026-11-10: the MCP-first plan built protocol, storage, and install infrastructure before any feature was shown to help agents. New direction: agents call the `specdev` CLI, and the CLI calls a local service for heavy work. The CLI passes the project root with each request. MCP already works with opencode and Claude Code (`server_status` and `decide` checked 2026-11-10); that alone is not a reason to keep it as the main interface. Research only: no code changes in this task. 0027's AST findings decide what the service indexes first.

## Review

Research only; no code changed. The Decision section answers every Plan step: services and shapes, transport, lifecycle, identity, MCP's fate, and why latency wasn't measured. Payload sizes are not listed per endpoint; the existing decide limits (16 KiB state, 8 questions) carry over, and code responses are bounded in 0029. `specs/binaries.md` is rewritten to the agreed contract. Follow-up drafts 0040, 0041, 0028, 0029, and 0033 were revised and approved in one batch; 0030, 0036, and 0037 got direction notes only and get their full revision when picked up.

## Summary

Chose HTTP + JSON over a user-only Unix socket (axum `specdev-server`, CLI as the only client), recorded the lifecycle and identity rules, and rewrote `specs/binaries.md` to that contract.

## Log

- 2026-11-10 created: service protocol research
- 2026-11-10 set source User 2026-11-10: drop MCP-first; specdev CLI calls a local service for heavy work (stats, SurrealDB cache, AST, call graph, TinyJev); research the protocol first
- 2026-11-10 scope add specs/tasks/0039-service-protocol-research.md — research output and the agreed contract
- 2026-11-10 scope add specs/binaries.md — research output and the agreed contract
- 2026-11-10 scope add specs/ideas.md — research output and the agreed contract
- 2026-11-10 draft approved: Approved 0039, 0040, 0041, 0028, 0029, 0033: close the protocol research on HTTP+JSON over a user-only Unix socket; replace MCP with an axum specdev-server on that socket (status, decide) and a shared specdev-api crate; add the CLI service feature (default on) with service status and decide; add the in-memory SurrealDB cache; move code stats, outline, and call graph to the server with CLI commands; make specdev stats a service call and drop syn from the CLI; scopes as listed in each task file.
- 2026-11-10 advance draft → ready
- 2026-11-10 scope approved: specs/tasks/0039-service-protocol-research.md, specs/binaries.md, specs/ideas.md
- 2026-11-10 advance ready → in-progress/implement
- 2026-11-10 baseline: .gitignore@2f183e431754, crates/mcp/src/server.rs@f4799a81da0c, crates/mcp/tests/http.rs@edc8c2648f6d, docs/mcp.md@6ecdad136ab0
- 2026-11-10 advance in-progress/implement → in-progress/verify
- 2026-11-10 advance in-progress/verify → in-progress/review
- 2026-11-10 advance in-progress/review → approval
- 2026-11-11 approved: Accepted 0039, 0040, 0041, 0028: HTTP + JSON over a user-only Unix socket chosen and specs/binaries.md rewritten; MCP replaced by specdev-server with the specdev-api crate; CLI service feature with service status and decide; in-memory SurrealDB cache with project rows and /v1/project/reset.
- 2026-11-11 advance approval → done

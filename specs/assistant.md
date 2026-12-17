# Assistant: an MCP server for an always-on agent

Draft 2026-12-04, for review. The assistant is a ZeroClaw agent on the host that also runs SurrealDB. It should know every project and how it's doing, mail any project's orchestrator, and get mail back. ZeroClaw grants tools only as an MCP bundle, so specdev ships an MCP server for it: one extra client with a narrow view. The CLI and coding agents keep talking to specdev-server over its socket.

^^^ On the host which run remote SurrealDB our server use
&&& The sentence seems cut off. Do you mean specdev-server itself should run on the store host and serve the assistant, instead of a separate `specdev-mcp` with its own store connection? Note: the shared `crates/store` below is the same idea as point 2 of `specs/tracks/refactoring.md` (repository traits plus a SurrealDB implementation), so the two should be designed together.

## What the assistant can do

- **See projects:** every stored project with its name, description and status.
- **See how a project is doing:**
  - task counts by status, stage, kind and priority;
  - how many wait for approval, and how many are blocked;
  - the oldest in-progress task's age;
  - tasks created and done in the last 7 and 30 days;
  - body size, average and largest;
  - one row per open task: short id, title, status, stage, priority, age.

  Task bodies, plans and history never leave the store.
- **Mail:** read its inbox (with a wait), read a thread it is in, start a thread with any address (`orch@<slug>`), and reply.
- **Receive mail:** any project's `orch` writes to it with `specdev msg send --to assistant`.

It can't create, edit, tick, move, approve, close or drop tasks, read spec files, or reach git.

## Design

- **Where it runs:** a `specdev-mcp` binary on the store host. ZeroClaw starts it as a child over stdio. specdev-server runs on the operator's machine behind a user-only socket and isn't reachable from there, so `specdev-mcp` opens its own store connection and uses the same repository code as the server.
- **Shared code:** a new crate `crates/store` (`specdev-store`) holds what both binaries share: the database connection, the schema, and the repositories (projects, mail, tasks, events, the new stats). `crates/server` and `crates/mcp` both depend on it, so both enforce the same rules and return the same refusals. Each binary keeps only its own transport: HTTP on the socket, MCP on stdio.
- **Access control in the repository layer, by construction:**
  - `specdev-mcp` builds only the repositories the assistant may use: projects (read), mail, and a new read-only stats repository.
  - The task repository is never built there, so task writes and bodies are code it doesn't contain, not a check that could be skipped.
  - Mail rights stay inside the mail repository and are checked per call against the caller.
- **Identity:** whoever starts the process is the assistant. Its name comes from the environment (`SPECDEV_MCP_AGENT`, default `assistant`). There is no listener and no token.
- **Protocol:** rmcp (3.12, MCP 2026-07-28) with the stdio transport. Tool output is TOON text.

## Mail changes

- **A global address.** `assistant` is an address without a project. A bare `assistant` always means the global mailbox, never a local agent of that name. A thread the assistant starts belongs to the recipient's project, as every thread does now. A thread an `orch` starts with the assistant belongs to that orch's project.
- **Retry-safe sends.** A send can carry a `key`. A second send from the same caller with the same key returns the first message instead of a duplicate. This covers a model calling the tool again after a timeout.
- **Rate limit.** `specdev-mcp` caps sends per minute; the body and subject caps apply as for every caller.

## Tools

- `projects`: every project with its headline numbers.
- `project_stats <slug>`: the full stats and open-task rows for one project.
- `mail_inbox [wait]`: threads with unseen messages, long poll up to the given seconds.
- `mail_thread <id>`: one thread the assistant is in, oldest message first; marks it seen.
- `mail_send <to> <body> [subject] [kind] [thread] [reply_to] [key]`: start a thread or reply.

## Work

1. Move the store modules out of `crates/server` into `crates/store`, then add the global `assistant` address and the send `key` there.
2. The stats repository, tested on the in-memory store.
3. `crates/mcp` with the tools, the rate limit, a stdio round-trip test, and a deployment note in `docs/server.md`.

## Open questions

- Should the assistant see closed threads it was in, or only open ones?
- Does `orch` need a way to list everything the assistant sent across projects, or is each project's inbox enough?
- Spec files as MCP resources, later: a brief stored with the project, or clones on the store host?

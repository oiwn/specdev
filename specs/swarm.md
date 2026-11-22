# Swarm — multi-agent specdev

Design draft from the operator session 2026-11-21 (planning only, nothing built). Target: the machinery for release 0.6. Built in small steps: first one orchestrator driving one worker, then the full crew. Related: `specs/factory.md` (pipeline, "Future: parallel execution"), `specs/tracks.md`, `specs/binaries.md`, task 0046 (mailbox research), task 0016 (complexity hint).

## Goal

- The operator talks to one main agent, the **orchestrator** (Claude Code). It tracks state, plans, splits work into tasks, reviews, and commits.
- Cheap **workers** (opencode or Pi on GLM-5.3-flash) do the hands-on work in their own terminals. The operator can watch every agent live.
- All agents share one interface for state and messages: the `specdev` CLI. No MCP setup.
- Token use stays low: agents sleep while nothing happens, prompts are short pointers to task files, the orchestrator reads short reports instead of transcripts.
- Cloud first on free or almost-free tiers, every external service behind a backend interface, so moving to local services later is a configuration change.

## Decisions so far

- **No worktrees for now.** One coder edits the main checkout; the tester never edits source. Worktrees go to `specs/ideas.md` (see "Later").
- **herdr is the agent runtime and the visible workspace.** It replaces rmux for this project first. Details: `specs/herdr.md`.
- **specdev builds the workspace; herdr runs the agents.** `specdev ws up` builds the session from `.ws.ron` and starts the crew (the `herdr` feature exception in `AGENTS.md`). After that, the orchestrator drives the agents with the `herdr` CLI directly; specdev has no `agent` commands (operator 2026-11-22, 0054 dropped). Recipes: `skills/orchestrator/SKILL.md`.
- **Local TinyJev is dropped.** It was weak for general use, Candle is a heavy dependency, and the 0.6B model held about 1.2 GB of memory for little value. Decisions go to cloud Jev through a backend interface.
- **The coordination store is SurrealDB in the cloud** (free tier), reachable from Surrealist or Studio. The CLI keeps no database dependency; only the server holds a client.
- **No polling.** Agents never poll the database or each other. herdr carries the wake-up signal; the store is touched only when an agent posts or reads after waking.
- **A2A is not implemented.** It targets cross-vendor networked agents (Agent Cards, auth, JSON-RPC). Its task-lifecycle vocabulary (submitted, working, input-required, completed, failed) is borrowed for message kinds.
- **Task files in git stay the source of truth.** The store holds coordination and audit data only, never a second copy of task state.

## Crew and roles

- **orchestrator** — Claude Code. Talks to the operator, plans, splits tasks, routes them, reviews diffs, runs the full acceptance once per task, commits, and is the only writer of shared files (`CHANGELOG.md`, `README.md`, `specs/overview.md`).
- **coder** — opencode or Pi, GLM-5.3-flash. Implements one task at a time with `cargo check -p …` and narrow tests. Docs tasks are tasks with a docs scope.
- **tester** — opencode or Pi, GLM-5.3-flash. Runs stand scenarios and real usage with a pinned binary, reports pass or fail and the failing step. Never fixes.
- **researcher** — started on demand for `kind: research` tasks, in its own tab. Writes results into the task's `## Findings`, which the orchestrator reads. Open: a fourth permanent agent, or the orchestrator's own subagents for quick lookups.
- Division is by role, not by crate: file ownership is already the task's `scope`.

## Screen layout

Tabs follow today's `.ws.ron`, with its second tab (a single opencode today) becoming the crew:

- Tab 1 **spec**: `specdev tui`.
- Tab 2 **crew**: the orchestrator on the left half; the right half split top and bottom into coder and tester. The three main agents share one screen.
- Tab 3 **code**: `hx`.
- Tabs **cmd** and **files** (`yazi`) as today.
- Tab **research**: created on demand, closed when done.

## herdr

herdr hosts the agents and the operator's tabs; specdev builds and closes the workspace (`specdev ws up|down|status` from `.ws.ron`), and the orchestrator drives the agents through the `herdr` CLI. Research, gotchas, the client crate, the session file format, and the commands live in `specs/herdr.md`.

## Mailbox and audit — SurrealDB (research next)

Needs a research session before any schema. Inputs for it:

- **Products to compare:** SurrealDB Earth (serverless on Cloudflare; free tier 3M requests, 10 GB storage, 100 database hours per month; HTTP and WebSocket; ACID transactions), the regular Cloud Start instance, and SurrealDB Agent Memory (managed per-context data plane with its own data API; possible home for agentic memory).
- **Unknowns:** how database hours are counted (scale-to-zero idle timeout), whether Earth supports live queries, request size limits, the Rust client's binary size with only the remote protocol enabled (measure it, as with the 54.3 MB → 8.4 MB removal).
- **Access patterns:** an agent reads its unread messages; the orchestrator reads all reports for a task; claim and release a task atomically; the audit trail per task and per agent; Jev cost per day; retention and compaction to fit the free tier; later, agentic memory.
- **Write discipline:** the server batches writes and caches reads; nothing polls; the store is touched on post and on read after a wake.
- **Offline:** when the cloud is unreachable, mail commands fail softly and task files keep working.
- **Commands sketch** (from 0046): `specdev mail post|read|wait`, `--kind`, `--task`, `--format json|toon`.

## Decisions model — cloud Jev

- Jev (TypeSafe) is on OpenRouter: Decisions API `POST https://openrouter.ai/api/alpha/decisions` and System One API `POST https://openrouter.ai/api/v1/systemone`. Input tokens are billed, output is free, each response carries `usage.cost`.
- Pin a version (`typesafe/jev-1.14`). Log `usage.cost` to the audit trail as a budget guard. Keep states small (a summarised call-log tail, not raw logs).
- Candidate uses, all advisory, none gate an action: stuck-worker detection from the last calls of an agent; whether a report needs the orchestrator now or can queue; proposing `kind` and `complexity` for new tasks.
- Eval harness: a JSONL set of state, questions, and expected answers, labelled from stand outcomes and operator approvals; measure accuracy, calibration, latency, cost. No gain over a plain heuristic means drop it.

## Backends

External services sit behind traits in specdev-server; the server is the only process that holds credentials, so agents never see API keys. Sketch:

```rust
trait Runtime { /* start, prompt, wait, stop, status */ }  // herdr → tmux or local processes later
trait Store   { /* mailbox, claims, audit events */ }     // SurrealDB cloud → local SurrealDB later
trait Decider { /* System One request → response */ }     // OpenRouter Jev → any System One endpoint later
```

## Task routing fields

- `kind`: `code`, `docs`, `research`, `test` — picks the role.
- `complexity`: `s`, `m`, `l` — `l` means the orchestrator splits the task before anyone codes it. Builds on draft 0016; Jev may propose, the orchestrator confirms.
- Several tasks in progress at once with disjoint scopes, as designed in `specs/factory.md` ("Future: parallel execution"); an `owner` field and `task claim|release`.
- Shared files (`CHANGELOG.md`, `README.md`, `specs/overview.md`) are integration-owned: kept out of task scopes, written by the orchestrator. Today 0011, 0012, and 0047 all list `README.md`, which would otherwise serialise them.

## Stands

- A stand is a throwaway git repo with `specdev init -y` and a `scenario.md` (steps and expected outcomes), run by the tester in about five minutes with a pinned binary.
- Each agent runs with `SPECDEV_SESSION=<role>`, so the call log shows every specdev call per agent; harness transcripts add the other tool calls.
- Multi-agent stands (two agents racing for one task) test claims and the mailbox themselves.
- The first stand compares worker harnesses: opencode and Pi on the same model and scenario. Pi advertises a system prompt plus tool definitions under 1,000 tokens.

## Files under ~/.specdev

Split per project:

```text
~/.specdev/projects/<id>/logs/calls-YYYY-MM.jsonl
~/.specdev/projects/<id>/tmp/stands/<name>/
~/.specdev/projects/<id>/tmp/bin/          # pinned binaries for the tester
```

## Token rules

- Prompts are pointers ("Run task 0048"), never pasted plans.
- The orchestrator reads reports and `task show --format toon`, not transcripts or full diffs unless reviewing.
- Agents sleep on herdr waits; nothing polls.
- Cheap models do implementation and testing; the orchestrator plans and reviews.
- Workers run narrow builds and tests; the full workspace acceptance runs once per task.

## Context lifetime

Long-running agents accumulate context across tasks: after one task each, coder held 47.3K and tester 56.2K. Decided in task [0053](tasks/done/0053-agent-context-and-tui-quit.md) from measurements on a stand; the facts are in `specs/herdr.md` (Context resets).

- **Orchestrator: operator-managed for now** (2026-11-22). The operator compacts or clears it by hand while tuning the workflow; specdev builds nothing for it yet.
- **Workers: a fresh session at each new task.** A fix round on the same task keeps the session.
- **How: herdr's prompt plus the agent's own commands; no specdev machinery for now** (operator 2026-11-22, after the live tries). The orchestrator calls the `herdr` CLI directly:
  - **new task:** `herdr agent prompt <name> "/new"` gives a fresh session in a few seconds. No model turn runs, so herdr never reports `working`: wait for `idle`, not for `working`. herdr keeps showing the old session id until the next prompt.
  - **long fix round:** `herdr agent prompt <name> "/compact"` keeps a summary; `working → done` in 4.8 s on the live coder, same session id.
  - **Only real command names:** opencode 2.3.2 has no `/clear`. Typed through herdr, it reached the model as the chat text `/new/clear` (mangled by the slash autocomplete) and cost a turn. Use `/new` and `/compact` only.
- **Fallback, measured:** quit the agent's `opencode` pid (`SIGTERM`, the pid from `pane.process_info`), wait until the name has left `agent list`, then `agent start` with the same name and pane: about 4 s, the old session kept in opencode's history.
- **Rejected:**
  - **`DELETE /api/session/<id>`:** it resets one TUI but erases the session's history.
  - **A worker clearing itself:** a worker deleting its own session only cut off its turn.

  opencode's API has no callable per-TUI "new session" or "quit": `tui.*` commands are server-to-TUI events.
- **Later, by session id:** opencode accepts prompts through `POST /api/session/<id>/prompt`, and herdr sees the turn as `working → idle` (measured). Its context size is the last assistant message's `tokens` in `GET /api/session/<id>/context`. Both need the session id, which herdr learns only after the first prompt of a fresh session. **Open:** starting opencode with `--session <id>` so the id is known up front (not tried).

## Phases

0. **herdr session up.** Done: `crates/herdr` and `specdev ws up|down|status`; the specdev repo is off rmux. The orchestrator drove coder and tester through the `herdr` CLI on 0052 and 0053 (`specs/herdr.md`, Phase 0 trial).
1. **Tester and stand runner,** per-project `~/.specdev` layout, `SPECDEV_SESSION` per role, opencode versus Pi.
2. **Routing and parallel tasks:** `kind` and `complexity`, several in-progress tasks with disjoint scopes, `task claim|release`.
3. **Mailbox and audit** on SurrealDB, after the research session.
4. **Cloud Jev** as wake filter and task-label proposer, with the eval harness built on stand data; remove Candle and the local model from the server.

## Hands-on checks before building

- herdr checks: done 2026-11-21, see `specs/herdr.md` (Hands-on results); integrations, worker permissions, and attach remain open there.
- SurrealDB checks: see "Mailbox and audit" (unknowns).
- Jev on OpenRouter: whether its System One request and response shapes match the old local `/v1/decide` closely enough to keep the `decide` CLI surface.

## Later (ideas, not planned)

- **Worktrees** for a second coder: with `build.build-dir = "{cargo-cache-home}/build/{workspace-path-hash}"` (Cargo 1.91+) and sccache as `rustc-wrapper`, each worktree gets its own build directory outside the repo and shares compiled dependencies. herdr has `worktree.*` methods. Task state must then resolve to the main checkout's `specs/` (`git rev-parse --git-common-dir`), and the pool must sit inside a trusted root.
- **Moving build output out of the repo** for every project now: `build-dir` moves intermediates, `./target` keeps final binaries. sccache saves compile time across projects, not disk.
- **Remote agents**: herdr can run agents on machines over SSH (`--machine`), a fit for the cloud-first direction.
- **Agentic memory** on SurrealDB Agent Memory.

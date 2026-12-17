# specdev — overview

specdev is a Rust CLI, a local server and bundled agent skills for specification-driven development with coding agents. Specs and tracks live in the repo as Markdown. Tasks live in a store behind specdev-server, and agents and the operator change them through the CLI and the TUI. specdev also measures code: `specdev stats` gives per-function complexity, nesting and length, with Rust as the first-class language. This file is the entry point for developing specdev itself; the workflow the skill teaches is in `skills/specdev/SKILL.md`.

Related work: Nguyen & Nguyen, *SDAD: Spec-Driven Agentic Development for the AI-Native SDLC* (arXiv:2608.20341, 2026), a position paper that reaches the same conclusions: precise specs, explicit gates, verification separate from synthesis, human sign-off. Cite it as related work, not evidence. Ideas from it that specdev doesn't have yet: verifiers independent of the implementer, and per-task provenance.

## Core idea (operator, 2026-12-16)

1. **Specs and tracks live in the repo.** Specs describe how each part should work. Tracks are large pieces of work, done unit by unit.
2. **The task is the core unit.** Tasks live in the store, not in files. The lifecycle is in `specs/tasks.md`:
   1. an agent drafts a task from a note or an idea;
   2. the operator reviews the plan with `^^^` remarks, and the agent answers with `&&&`;
   3. the operator approves the plan with `a` (no open remark may be left);
   4. an agent builds and verifies it;
   5. the orchestrator reviews it;
   6. the operator approves the result;
   7. done.
3. **A crew does the work:** an orchestrator talks to the operator and briefs cheap workers in a herdr workspace (`specs/crew.md`).

## Design principles

The rules are in `AGENTS.md`, "Design principles":
- a tool for agents, not an orchestrator;
- agent-agnostic, with the herdr workspace as the one exception;
- runs no project commands;
- structured state goes through commands, prose stays agent-edited;
- macOS first, then Linux.

## Map of the specs

- **How things work:**
  - `specs/tasks.md`: the task lifecycle, gates, scope, parallel tasks;
  - `specs/tracks.md`: tracks;
  - `specs/crew.md`: the orchestrator and workers;
  - `specs/tui.md` and `specs/stories.md`: the TUI;
  - `specs/website.md`: the site;
  - `specs/assistant.md`: an always-on assistant (draft).
- **What crosses a boundary:** `specs/protocols/`:
  - `client-server.md`: CLI to server;
  - `store.md`: what the server keeps;
  - `events.md`: the call log;
  - `export.md`: backups;
  - `herdr.md`: the workspace.
- **The binaries:** `specs/binaries.md`: builds, features, lifecycle, releases, measurements.
- **Planning:**
  - `specs/ctx.md`: now;
  - `specs/roadmap.md`: committed;
  - `specs/ideas.md`: maybe;
  - `specs/tracks/`: work in progress.

## Code map

- **`src/`**, the `specdev` CLI:
  - commands in `main.rs`;
  - the shared Markdown parser `md.rs` (all Markdown analysis goes through it);
  - `check`, `fmt`, `scan`, `status`, `list`;
  - `task/` (the client side of stored tasks, gates in `gate.rs`);
  - `track/`;
  - `service/` (server commands and the HTTP client);
  - `ws/` (herdr workspace);
  - `tui/` (tui-realm);
  - `skill.rs` (bundled skills via `include_str!`);
  - `stats.rs` (thresholds over the server's metrics).
- **`crates/api`** (`specdev-api`): types both binaries share: routes, events, the task model and pipeline moves, export, paths, trust. Its split is point 1 of `specs/tracks/refactoring.md`.
- **`crates/server`** (`specdev-server`): axum on a Unix socket; repositories over SurrealDB for tasks, mail, projects and events; the syn stats engine; the decider.
- **`crates/herdr`** (`specdev-herdr`): the herdr socket client.
- **`skills/`:** the shipped skills, in their install layout.
- **`database/schema/`:** the SurrealDB schema.
- **`website/`:** the Zola site.

## Build & test

`cargo fmt --check && cargo build && cargo test && cargo clippy --all-targets -- -D warnings`. `prek.toml` adds `specdev check --staged`, `typos` and `gitleaks`. Tests stay network-free: the decider is tested against a fake.

## Dependencies

Keep the tree small; justify any addition in the change that adds it.

- **CLI:**
  - `clap`, `thiserror`;
  - `serde`, `toml`, `serde_json`, and `toon-format` (defaults off);
  - `chrono`;
  - `comrak` (defaults off; an AST with positions, never used to re-render);
  - `glob` (no dependencies; `globset` rejected);
  - `ratatui` 0.30 and `tuirealm` 4.1 (crossterm only), for the TUI;
  - `ron`, for `.ws.ron` (`herdr` feature).
- **Git:** the `git` CLI, read-only; no `git2` or `gix`.
- **Server:**
  - `axum` and `tokio`, serving HTTP on the socket;
  - `syn` and `proc-macro2`, for code stats (tree-sitter rejected: it needs a C toolchain);
  - `ureq` with rustls and `dotenvy`, for the hosted decider;
  - `tracing-subscriber`;
  - `surrealdb` 4 (`protocol-ws`, plus `kv-surrealkv` behind `embedded`). Its cost is in `specs/binaries.md`, Measurements.
- **Shared:** the CLI shares only `specdev-api` with the server, and `specdev-api` adds nothing the CLI doesn't already have.

## Gotchas

- **Skills are embedded** via `include_str!`. Changes reach users only after a reinstall and `specdev skill update`. Without a version bump, `skill check` shows an updated bundle as locally modified.
- **`init`** appends to `AGENTS.md` (the managed block); every other file is written only if missing. `init` and `skill` are text-only, so `--format json|toon` on them errors.
- **The git environment passes through,** so `--staged` in a hook reads the hook's index. End-to-end tests run spawned commands through `isolated()` and point `HOME` at a tempdir.
- **Test fixtures with trailing spaces** use `concat!` with escapes, because editors strip them.
- **comrak** counts `1. [x]` as a task item; `md` counts only bullet task items.
- **Server logs** ignore `RUST_LOG`; use `SPECDEV_SERVER_LOG`.
- **macOS limits a socket path to 103 bytes;** the server refuses longer ones and suggests `SPECDEV_SERVER_SOCKET`.
- **Code-stats paths** are relative to the caller's folder (the `specdev-root` header). The server never reads `specdev.toml`; the CLI applies the thresholds.
- **Socket tests must not bind listeners** in the test process: on macOS a server spawned by a parallel test can inherit them. Make a stale socket by SIGKILLing a real server.
- **`service start`** can't be covered end to end from the CLI tests; the failure paths go through `SPECDEV_SERVER_BIN`.
- **ratatui 0.30** is split into several crates and moved APIs compared with most examples; trust its own docs. Render tests run headless on `TestBackend`.
- **tui-realm:** no listener thread; keys go through `Model::handle`. Its spelling `umount` fails `typos` in prose.
- **The TUI never holds the project lock** while running; it polls mtime and size every 250 ms.
- **This repo dogfoods** its own `specs/` and `specdev.toml` (`forbid_tables = true`).

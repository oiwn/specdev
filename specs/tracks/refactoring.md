# Track: refactoring

## Goal

Make the codebase easy to read and change. That means crates with one purpose each, storage behind a repository layer, small modules instead of god files and god functions, readable `stats` output, and every protocol written down as a spec. This track holds the points; each point is cut into stored tasks. Operator, 2026-12-17: "heavy bookkeeping and refactoring".

## State (measured 2026-12-17 with `specdev stats`)

- **CLI `src/`:** 42.4k lines, 1,858 fns, 111 hotspots.
- **Server `crates/server`:** 23.2k lines, 808 fns, 95 hotspots.
- **`crates/api`:** 4.7k lines, 6 hotspots.
- **`crates/herdr`:** 1.1k lines, 3 hotspots.
- **Largest files:**
  - server: `task/surreal.rs` 5,022 lines, `http.rs` 4,220;
  - CLI: `tui/app.rs` 3,669, `tui/tests_behavior.rs` 3,278, `task.rs` 2,171, `skill.rs` 1,958.
- **Worst functions by cyclomatic complexity (the number of independent paths through the code):**
  - `src/task.rs run` 62, 264 lines long;
  - `src/tui/app.rs update` 44;
  - `crates/server/src/task/surreal.rs move_task` 42;
  - `crates/server/src/export.rs preflight` 40 and `validate_project` 38;
  - `src/main.rs main` 37;
  - `src/tui/view.rs block_view` 37;
  - `crates/server/src/telemetry.rs head` 36.

## Decisions (operator 2026-12-17)

- **Order:** specs first (protocols, storage), then the `api` split, then the store crates, then the `http.rs` split and the client library, then the god functions and the `stats` output. Each step builds, passes the checks and ships on its own.
- **The `api` crate becomes two crates:** protocol and core. Not "common", because that name attracts everything.
- **Storage:** repository traits plus a SurrealDB implementation. There is no second in-memory backend; tests keep SurrealDB's in-memory engine and move out of the modules.
- **Multiplexer:** a narrow trait with herdr as the only implementation. herdr stays the operator's tool.

## Open questions

The operator answers these here; the answers move into Decisions and into the points below.

1. **Store crates:** one crate (`specdev-store`, with SurrealDB behind a feature) or two (`specdev-store` and `specdev-store-surreal`)? Two lets a build leave SurrealDB out completely.
2. **Services layer:** where do the pipeline gates, legal moves and ownership live? In the server, between the handlers and the store, or in core so both binaries share them? Today `move_task` partly repeats the rules from `pipeline.rs`.
3. **Export format and event kinds:** they cross the socket but are also domain data. Do they go to protocol or to core?
4. **Runtime trait home:** core, `crates/herdr`, or a small `specdev-runtime` crate?
5. **Protocol specs layout:** one file each in `specs/`, or a `specs/protocols/` folder (client-server, events and the call log, export format, store schema, herdr socket)?
6. **`stats` default:** only files with hotspots, plus a `--all` flag? Should it always show the top N worst functions, even ones under the limits?
7. **Limits after the split:** set file and function size limits in `specdev.toml`, so `stats` and `check` hold the line?
8. **The `specdev-api` name:** the specdev skill and docs name `specdev-api`. The crate rename changes the publish order (protocol, core, herdr, server, CLI) and every reference. Is that fine for 0.6, or should 0.5.x keep the name `specdev-api`?

## 1. Crate layout: split `api`

- **Problem:** `crates/api` (`specdev-api`) mixes three things:
  - the wire contract: `routes.rs`, `event.rs`, the header constants;
  - domain types and rules: `task.rs`, `pipeline.rs`, `project.rs`, `export.rs`;
  - file-system and policy code: `paths.rs`, `trust.rs`, `calllog.rs`.

  Its doc says it is "the contract between the CLI and the server", but half of it isn't.
- **Direction:**
  - `specdev-protocol`: only what crosses the socket: the route paths, request, reply and error bodies, the headers, and the event envelope. It depends on serde only.
  - `specdev-core`: the domain: task, status and stage, the pipeline's legal moves, project, the export format, `~/.specdev` paths, trust and the call log.
  - The CLI and the server depend on both.
- **Open:**
  - Does the export format belong to the protocol, since it crosses the socket in export and import, or to core?
  - Do the event kinds belong to the protocol or to core?
  - The release order in AGENTS.md and `publish.yml` changes: protocol and core first, then herdr, then server and CLI.

## 2. Storage: repository layer

- **Problem:**
  - SurrealDB is used directly in `export.rs`, `database.rs`, `events.rs`, `http.rs` and `testkit.rs`.
  - The repository traits already exist: `TaskRepo`, `MailRepo`, `ProjectRepo` and `EventRepo`, each with a `surreal` module beside it (`specs/protocols/store.md`). But they live inside the server crate, and nothing forces the rest of the code to go through them.
  - `task/surreal.rs` is 5,022 lines, much of it tests.
- **Direction:**
  - Repository traits per aggregate: tasks, mail, projects, events. Each trait offers a small, fixed set of operations: versioned writes, moves and queries by need, never general queries.
  - The SurrealDB implementation lives behind the traits. The schema, embedded and remote connections, and migrations (b3ok) belong to it.
  - No `surrealdb::` anywhere else: http handlers, export and import, and telemetry all go through the traits.
  - Tests that run against SurrealDB's in-memory engine are integration tests. They move out of `#[cfg(test)]` modules into the crate's `tests/` folder, with a shared test kit there.
- **Open:**
  - One crate (`specdev-store` with a `surreal` module behind a feature), or two (`specdev-store` for the traits and `specdev-store-surreal` for the implementation)? Two crates let a build leave SurrealDB out entirely; one crate is less to publish.
  - Where the services (pipeline checks, gates, ownership) live: in the server between the handlers and the repositories, or in core.
  - Whether the `embedded` and `remote` features move to the store crate.

## 3. Server HTTP layer

- **Problem:** `crates/server/src/http.rs` is 4,220 lines: 72 async fns and every route family, the middleware and the error mapping.
- **Direction:** task 6x24 splits it by family, one file each, each returning a sub-router. After point 2, handlers call services or repositories only.
- **Tasks:** 6x24.

## 4. CLI HTTP client

- **Problem:** `src/service/client.rs` writes HTTP/1.1 by hand: it formats the request line, then parses the status line, the headers and chunked bodies itself.
- **Direction:** a maintained library over the Unix socket, keeping the `Client` API.
- **Tasks:** 63vb.

## 5. Multiplexer abstraction

- **Problem:** `specdev ws` calls `crates/herdr` directly. A second terminal multiplexer, such as tmux or zellij, would mean touching every `ws` command.
- **Direction:**
  - A narrow trait that `ws up`, `ws down` and `ws status` code against: connect or start a session, find or create the workspace, apply a tab layout, type into a pane, start and stop an agent, wait for a pane's shell, snapshot, stop and delete the session.
  - `crates/herdr` is the only implementation; there's no second backend until one is wanted.
  - The old swarm design called it `Runtime`.
  - The agent operations that specdev doesn't wrap (prompt, wait, read) stay outside the trait. The orchestrator calls herdr directly, as AGENTS.md says.
- **Open:** whether the trait lives in core, in `crates/herdr`, or in a small `specdev-runtime` crate.

## 6. `stats` output

- **Problem:** the output is hard to read. `cc` isn't explained, every file gets a line even with nothing to report, nothing is coloured or aligned, and hotspots appear in file order, not worst first. For example:

  ```
  crates/herdr/src/client.rs: 37 fns, max cc 10, deepest nesting 1, longest 35 lines, 1 hotspot(s)
    ! call_with_timeout:81  cc 10  nest 1  len 35  (complexity)
  ```
- **Direction:**
  - Full words: complexity, nesting, lines. A one-line legend explains complexity and the limits from `specdev.toml`.
  - Hotspots first, sorted worst first, as aligned columns: file:line, function, complexity, nesting, lines, and which limit each one breaks.
  - Colour by how far over the limit a value is (yellow over, red far over). Colour only on a terminal, plain when piped, following `NO_COLOR` and `--color`. Uses `anstyle` and `anstream`, already in the build through clap (see "Colored, nicer CLI output" in `specs/ideas.md`).
  - By default show only files with hotspots, plus a summary line. `--all` shows every file.
  - `--format json|toon` stays unchanged for agents.
- **Rust is the first-class language** for stats (`specs/ctx.md`, Inbox).
- **Open:** whether the default should also show the top N functions overall, even when they are under the limits.

## 7. CLI god functions and files

- **Problem:**
  - `src/task.rs run` handles every task subcommand in one function: complexity 62, 264 lines.
  - `src/main.rs main` 37.
  - `src/tui/app.rs` is 3,669 lines, and its `update` is 44.
  - `src/tui/view.rs block_view` 37.
  - `src/tui/tests_behavior.rs` is 3,278 lines.
- **Direction:**
  - one handler per subcommand (`src/task/cmd/<name>.rs` or similar), with `run` only dispatching;
  - `main` only parses and dispatches;
  - `tui/app.rs update` split per screen or per message family;
  - the behaviour tests split per screen.
- **Open:** whether to set file and function limits in `specdev.toml` once the split is done, so `stats` keeps them.

## 8. Server hot spots

- **Problem:**
  - `task/surreal.rs move_task` 42;
  - `export.rs preflight` 40 and `validate_project` 38;
  - `telemetry.rs head` 36;
  - `telemetry.rs`, `export.rs` and `mail.rs` are each 1,500–1,700 lines.
- **Direction:** after point 2, split each by step, such as one function per check in `preflight`. `move_task` should use the pipeline rules from core rather than repeating them.

## 9. Protocol specs

- **Done 2026-12-17 (first pass):** `specs/protocols/` holds `client-server.md` (with the mailbox), `store.md`, `events.md`, `export.md` and `herdr.md`, each describing what is true today and checked against the code.
- **Left:**
  - extend `client-server.md` with the route bodies after point 1, or point to the protocol crate's docs;
  - keep the specs in step when points 1 and 2 move code.
- **Code comments still name the old `specs/herdr.md`:** `src/ws.rs` and `src/ws/config.rs`, including a user-facing error message. Fix them with the next `ws` change.

## 9a. Project detection, only half switched

From the old `specs/cleanup.md`: `specdev_api::trust::locate` sorts a folder into a trusted project, a candidate (an untrusted git repository, whose init hint names its git root) or outside. The server's `resolve` and the CLI's `project_slug` use it. Not yet switched:
- the "no specs, run specdev init" hints in scan, status, fmt, list, check, track and tui;
- init's own check of the current folder;
- the current folder sent as the root header.

## 10. Docs and specs bookkeeping

- or3x: docs move to the website, including the agent docs.
- mzch: sort all specs and docs, drop obsolete ones, match the core idea.
- Dead specs: candidates are found in mzch; the operator deletes them.

## Units

1. Protocol specs (point 9), orch, no code.
2. Storage spec: traits, operations, test layout (point 2), orch, no code.
3. Split `api` into protocol and core (point 1).
4. The store traits and the SurrealDB implementation; tests moved to `tests/` (point 2).
5. 6x24 and 63vb (points 3 and 4), in parallel, since they touch different crates.
6. The runtime trait over herdr (point 5).
7. CLI god functions (point 7).
8. Server hot spots (point 8).
9. `stats` output (point 6). It doesn't depend on the others and can go to a free worker any time.

## Checkpoints

- 2026-12-17: track opened with 10 points and 4 decisions; no code yet.

## Learned

# Store

What specdev-server keeps in SurrealDB: the engines, the tables, and the rules every write follows, as built on 2026-12-17. Schema: `database/schema/*.surql`. Connection: `crates/server/src/database.rs`. Repositories: `TaskRepo` (`crates/server/src/task.rs`), `MailRepo` (`mail.rs`), `ProjectRepo` (`project.rs`), `EventRepo` (`events.rs`), each with a `surreal` module beside it.

## Decided

- SurrealDB is the only store engine for now.
- **Embedded by default:** SurrealKV in `~/.specdev/db` (`SPECDEV_DB_PATH`), feature `embedded`, so a new user needs no database setup.
- **Remote as an option:** a SurrealDB server set with `SURREALDB_*`, used when `SURREALDB_HOST` is set, or always in a `--no-default-features` build.
- **Only the server touches the store.** The CLI never connects to it and sees only health.
- **Each repository is a closed set of operations,** not general queries. Moving all SurrealDB code behind them, into a crate of its own, is point 2 of `specs/tracks/refactoring.md`.

## Engines

- **Embedded:** opened once, before the socket is served, with the schema applied at startup. It is never dropped, because SurrealKV locks its folder until its engine winds down. A second server on the same folder exits at startup with "already open in another process". It needs a 32 MiB tokio worker stack.
- **Remote:** connects lazily. A failed connection or probe drops the client, so the next request tries again. The operator applies the schema with `surrealkit sync`.
- `service health` names the engine and whether it is reachable.

## Tables

- **`project`** (unique by `slug`): name, description, status, `remote`, created, updated. A project record is created on the first task route from a trusted root.
- **`task`** (unique by project and `short`, unique by project and `slug`, indexed by project and `updated`):
  - identity: `short` (the 4-character id), `slug`, `project`;
  - what it is: `title`, `kind`, `priority`, `risk`, `labels`, `grade`, `parent`, `source`, `body` (the Markdown);
  - where it is: `status`, `stage`, `assignee` (the owner after a start), `attempts`, `blocked_reason`;
  - approval: `approved`, `approved_scope`, plus the legacy `approval` string;
  - files: `scope`, and `baseline` (the files already dirty at the start);
  - `created`, `updated`, `version`.
- **`task_event`** (indexed by task and `at`): the task's history: `actor`, `kind`, `body`, and an optional `data` object.
- **`task_link`**, a relation from task to task (unique by in, out and kind): the link `kind`, such as `relates`.
- **`file`** (unique by project and `path`) and **`touches`**, a relation from task to file: the task → files graph that `task conflicts`, `task next` and the overlap check on a start read. The CLI sends it from the task scopes.
- **`thread`** (indexed by project): subject, an optional task, participants, status, `created_by`, created, updated.
- **`message`** (indexed by thread and `created`): `from`, `to`, kind, body, `reply_to`, created.
- **`cursor`** (unique by reader and thread): `seen_at`, per reader per thread.
- **`event`** (schemaless, indexed by kind and `at`, and by `request`) and **`event_offset`**: the mirror of the JSONL call log (`specs/protocols/events.md`).

Times are integers, milliseconds since the epoch.

## Writes

- **Versioned:** every task mutation names the `version` it read. A stale version gets 409 with the current version, and nothing is written. Comments are the exception: they append history and only move `updated`.
- **One transaction per operation:** a create and its `created` event; a move together with the start rules (`max_in_progress`, file overlap, owner claim); an import of one project.
- **Ids:** every task route takes a short id or a slug within the project.
- **Values are bound,** never formatted into SurrealQL.
- **Retries:** writes are serialized and retried over the whole error chain; reads retry too.

## Schema changes

- `DEFINE … OVERWRITE` makes the schema files safe to apply again.
- No migration story yet: a field rename or a new required field needs a plan for existing rows. That is the research task b3ok. The first known cleanup is dropping the legacy `task.approval` and the `approval` event kind (`specs/ctx.md`, Open).
- **Before any migration,** back up with `specdev service export --all` (`specs/protocols/export.md`).

# Export format

The portable backup of the store: what it holds, how it's ordered, and how an import applies it, as built on 2026-12-17. Types: `crates/api/src/export.rs` (`Export`, `FORMAT`). Server: `crates/server/src/export.rs`. Commands and examples: `docs/server.md`, "Export and import".

## Purpose

- Move projects between stores: embedded to remote, one machine to another.
- Back up before a schema change (b3ok) or a risky import.

## The document

JSON, `format: 1`, the only layout this server reads.

- `format`: the layout version.
- `exported_at`: the newest stored timestamp in the export, not the request time. Exporting the same data twice gives byte-identical files.
- `projects`: ordered by project key. For each project:
  - `project`: its metadata (slug, name, description, status, remote, created, updated);
  - `tasks`: every field, including the record key;
  - `task_events`: the task history;
  - `task_links`: the endpoints and the kind;
  - `threads`, `messages` and `cursors`: the mail.
- Every list is ordered by record key; relations by `in`, then `out`, then kind.
- **Record keys are part of the format,** including keys SurrealDB generated, so an import recreates the rows and their links exactly.

## Left out on purpose

- **The task → files graph** (`file`, `touches`): the CLI sends it again from the task scopes at the next start, `task conflicts` or `task next`.
- **Events:** the JSONL files are their source (`specs/protocols/events.md`).
- Code-stats caches and trusted roots.

The file includes message bodies and task bodies, so keep it private.

## Scopes

- `GET /export`: the trusted caller's project.
- `?project=<slug>`: one stored project by name, from any folder.
- `?all=true`: every project.
- Both scopes together, or an invalid slug: 422. An unknown project: 404. Asking never creates a record.

## Import rules

- `POST /import {export, dry_run?, replace?}`.
- **Validate first:** references and clashes are checked for the whole document before anything is written. `dry_run` stops there and reports the counts.
- **One project, one transaction.**
- **An existing project is kept** as it is, unless `replace` is set. Its imported rows go in beside the rows already there, and the reply says `project_kept`.
- **Any other clash refuses the import** and names the first key, and nothing is written. A clash is a task, event, link, thread, message or cursor key already present, or a short id or slug that another task of the project uses.
- `replace` overwrites records with the same keys, the project's metadata included.
- Keys and caller values are always bound as parameters; only fixed SQL fragments are formatted.
- The CLI allows 10 minutes for either transfer.

## Versioning

- A new optional field keeps `format: 1`.
- A renamed, removed or reinterpreted field raises `format`. The server then imports the old format through a converter, or refuses it with a clear message. Which of the two is decided with b3ok (schema migrations).

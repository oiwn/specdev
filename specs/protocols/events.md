# Events and the call log

What the CLI and the server record about every call, where it goes, and how it reaches the store, as built on 2026-12-17. Types: `crates/api/src/event.rs` (`Envelope`, `Kind`, `Data`) and `crates/api/src/calllog.rs`. The store copy: `crates/server/src/events.rs`.

## Purpose

- An audit trail: who did what, when, in which project, and with which result.
- Evidence for learning from real workflows: failure loops, command shapes, how long things take. Insights go to the operator first (AGENTS.md, Working rules).
- It never changes a result: write errors are swallowed.

## Files

- `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (default `~/.specdev/logs/`), one file per UTC month, mode 0600. Both binaries append to it.
- One JSON object per line.
- On by default; `SPECDEV_CALL_LOG=0` turns it off for either binary.
- The lines keep arguments and paths, so the files stay in the user's home. Request and message bodies are never logged, only their size: characters for prose, bytes for request bodies.

## The envelope

Every line, version `v: 1`:

- `id`: the event id, 13 digits of milliseconds since the epoch, a dash, then 10 random base32 characters. Ids sort by time and still differ within one millisecond.
- `at`: an RFC 3339 UTC time to the millisecond, such as `2026-11-25T16:41:01.123Z`.
- `v`: the envelope version.
- `source`: `cli` or `server`.
- `kind`: a dotted name (below).
- `actor`: who acted. For the CLI this is the `--as` name, else `SPECDEV_AGENT`, else `operator`; for the server it is the `specdev-agent` caller.
- `session`: `SPECDEV_SESSION`, else the project root. It is sent to the server in the `specdev-session` header.
- `project`: `{id, name}` when the call belongs to a project.
- `request`: the request id, `r` plus 10 base32 characters. The CLI makes one per invocation and sends it in `specdev-request`, so the server's lines join the CLI call they serve. The server keeps a caller's id only when it has exactly this shape.
- `outcome`:
  - `ok`;
  - `refused`: a rule said no (a usage error, an invalid name, a gate);
  - `error`: something broke (a file, the server, the store).
- `error_code`: a short code when the outcome isn't `ok`.
- `ms`: the duration.
- `summary`: one line for people.
- `data`: the kind-specific fields.

## Kinds

- **`cli.call`** (CLI): one `specdev` invocation: `argv`, `exit`, `version`, `cwd`, and `stdin_chars` when stdin was read.
- **`server.request`** (server): one answered request: `method`, `path`, `status`, `body_bytes`.
- **Mail** (server), ids and sizes only:
  - `mail.create_thread`: thread, message, kind, recipient, body and subject sizes;
  - `mail.post`: thread, message, kind, recipient, body size, `reply_to`, added participants;
  - `mail.mark_seen`: thread and the time seen through;
  - `mail.list_threads`: how many threads;
  - `mail.read_thread`: thread and how many messages;
  - `mail.close`: thread.
- **Task writes** (server), each with the task and, where versioned, the new version:
  - `task.create`: the title size;
  - `task.set`;
  - `task.approve`;
  - `task.scope`: the scope changed, with a reason;
  - `task.transition`: a status move;
  - `task.done`;
  - `task.comment`: a comment, report, review or remark appended;
  - `task.link`: a link added or removed.

## Old lines

Before the envelope, the CLI wrote a flat `CliCall` line with no `v`. Readers skip lines without `v` and `id`, and so do blank lines and torn writes. Such lines are counted, never fatal.

## The store copy

- The server mirrors the files into the schemaless `event` table, indexed by `kind, at` and by `request` (`database/schema/event.surql`).
- **The files are the source.** Dropping the table loses nothing, and `specdev events reindex` rebuilds it.
- **Loading is idempotent:** each event is stored under its own `id`, so a line read again replaces its record rather than adding one.
- **A background reader** polls every 2 s and keeps an offset per file in `event_offset`. The events and the new offset are written in one transaction. A store call gives up after 30 s; failures back off up to 60 s; a refused write is retried line by line, so one bad line doesn't stop the rest.
- Loading takes no lock that a request needs, so it never holds up a real operation.
- Events are not part of the export (`specs/protocols/export.md`); the files are backed up with the home folder.

## Versioning

- A new kind or a new optional field keeps `v: 1`. Readers ignore fields they don't know.
- Renaming or removing a field, or changing what one means, raises `v`.

## Open questions

- Watch reads (`mail.list_threads`) log on every TUI poll, about 720 lines an hour per TUI (noted on task mtbv).

# specdev CLI reference

Every command and flag of the `specdev` CLI, for agents. `SKILL.md` says when to use them; this file says exactly how. If something here disagrees with `specdev <command> --help`, the help text wins: tell the user, the reference is stale.

## Conventions

- Run every command from the project root (the directory holding `specs/` and `specdev.toml`).
- `--format text|json|toon` works on every command; default `text`. Use `json` or `toon` when you parse the output. `init` and `skill` accept only `text`.
- Exit codes: `0` success; `1` error, refusal, or `check`/`fmt --check` failure. Errors go to stderr as `error: …`.
- Task ids accept the full id (`0007-status-freshness`), the number (`7` or `0007`), or the slug (`status-freshness`).
- Commands that write task or track files (`task` subcommands except `list`, `show`, and `done --dry-run`; `track new` and `track checkpoint`; `fmt` without `--check`) wait for each other through a lock on `specs/tasks/`, so several agents in one project folder can run them at once. Every rewrite replaces the file in one step; nobody sees half a file.
- specdev never runs project commands (tests, builds, lints), never writes to git, and never launches agents. You run the commands; specdev checks the ticked boxes.

## Setup and skill

- `specdev init [-y]` — creates the missing scaffold: `specs/` (overview, ctx, roadmap, ideas, cleanup, `tasks/`, `tasks/done/`), `specdev.toml`, root `CHANGELOG.md` and `AGENTS.md` (adds the managed specdev section once). Existing files are kept; safe to re-run. In a git root it asks whether to trust the project for `specdev-server` (`~/.specdev/trusted.toml`); without a terminal it prints a hint instead. `-y` trusts without asking: never pass it unless the user tells you to.
- `specdev skill install [--local]` — installs the bundled skills (this one, `decide`, `code-health`, and with the default `herdr` feature `orchestrator`, `crew`, `workspace`). `--local` installs into the project's `.agents/skills/`; without it, globally. Overwrites installed files with the bundled version. With `--local` in a git repository, it also adds specdev's exceptions to `.agents/.gitignore` when that file ignores the installed skills (a `# BEGIN specdev` block specdev owns); the rest of the file stays as it is.
- `specdev skill update` — after the CLI is upgraded, brings the bundled skills to its version in each scope where any of them is installed (`~/.agents/skills/` and the project's `.agents/skills/`), and reports each skill as `skill install` does; any other scope is `not installed, skipped`. Writes only the bundled skills: other skills in those folders, and other files inside a bundled skill's folder, stay as they are. Sees to the project's `.agents/.gitignore` as `skill install --local` does.
- `specdev skill check` — reports whether each installed skill is current, stale (older specdev), or modified. Fix with `specdev skill update`; never hand-edit an installed skill. `specdev check` says the same for the project's local skill (`skill-stale`).

## Inspecting specs

- `specdev check [--staged] [--verbose]` — validates task files and their logs, `_index.md`, scope, ctx, tracks (`track-section`: a missing `## Goal`, `## Units`, or `## Checkpoints`), size limits, formatting, and the local skill. Errors exit 1, warnings don't. `--staged` checks only staged files against the scope, as warnings (pre-commit hook use). `--verbose` lists every size warning instead of summarizing those for unchanged files. Run it once per logical step, not after every state command.
- `specdev status` — health summary: open remarks, ctx progress, open tracks with their current unit, whether `specdev-server` is up, ctx warnings, archive nudge (a nudge means ask the user, not archive).
- `specdev scan` — `^^^` remarks across `specs/`, open task files, and open tracks, open vs resolved (`&&&` answered).
- `specdev list [--stats]` — spec files with header and size. `--stats` adds headings, checkboxes, remarks, words, code blocks, and tables per file.
- `specdev fmt [FILES...] [--check]` — normalizes Markdown in `specs/*.md`, open task files, and open tracks: joins hard-wrapped paragraphs, `-` bullets, one blank line around headings. Code, tables, links, and `^^^`/`&&&` lines stay as written. Explicit FILES must be inside that set; anything else is refused before any write. `--check` writes nothing and exits 1 if a file would change.

## Tracks

A track is `specs/tracks/<slug>.md`: plain Markdown you edit, open while the file is in that folder. Only `track checkpoint` writes it, and only the `## Checkpoints` section.

- `specdev track new <slug>` — creates the file from the template (Goal, State, Decisions, Units, Acceptance pre-filled with the project defaults, Learned, Checkpoints). Refused if it exists. Only when the user asks for a track.
- `specdev track list` — open tracks: current unit (the first `###` under `## Units`), units left, last checkpoint.
- `specdev track show <slug>` — goal, current unit with its checkbox progress, later units, Acceptance progress, open `^^^` count, the last three checkpoints, and the next step.
- `specdev track checkpoint <slug> "<summary>"` — adds `- YYYY-MM-DD — <summary>` at the top of `## Checkpoints` and a `CHANGELOG.md` entry (a day's checkpoints of one track share one entry while it is the newest). One line, no gates: run the Acceptance and update the track first. Never touches git.

## Tasks

A task file is `specs/tasks/<id>.md`: frontmatter and `## Log` are owned by specdev, the body is yours. Statuses: draft, ready, in-progress (stages implement, verify, review, fix), approval, done, blocked. Every state command checks the task before and after and refuses ("refused: this change would make `specdev check` fail") rather than leave it broken.

- `specdev task new <slug>` — creates a draft with the next free number and the sections from `specdev.toml` (Acceptance pre-filled with the project defaults), then regenerates `_index.md`. Slug: lowercase letters, digits, single dashes. Only when the user asks for a task.
- `specdev task list` — open tasks in queue order: in progress and approval, ready, draft, blocked.
- `specdev task show <id>` — state, Plan and Acceptance progress, log, and the next step.
- `specdev task index` — regenerates `specs/tasks/_index.md` (fixes `index-stale`).
- `specdev task set <id> <field> <value>` — sets `source`, `depends` (comma-separated task ids), `grade` (a name from `[quality.grade.*]`), or a configured extra field. `""` clears. Logged.
- `specdev task scope <id> add <PATHS...> --reason "…"` — adds files, directories, or globs to the scope; several paths in one call. Free in draft, logged as an expansion after approval. Paths can't contain `, ` or ` — `.
- `specdev task scope <id> rm <path> [--reason "…"]` — drops one scope entry, logged.
- `specdev task approve <id> --note "<confirmed string>"` — records the user's approval of a draft, in their words. Required before leaving draft. Only after the user confirmed the string.
- `specdev task advance <id> [--to <target>]` — moves to the next status or stage. Without `--to`: draft → ready → implement → verify → review → approval; fix → verify. `--to` takes `draft`, `ready`, `approval`, or a stage (`implement`, `verify`, `review`, `fix`); a later stage is walked step by step with every gate checked, and nothing is written if a gate fails. Never walks out of draft. Required from approval and blocked.
  - Gates: draft → ready needs no open `^^^` and a recorded approval; ready → implement needs no other task in progress or approval; implement → verify needs every Plan box ticked; verify → review needs every Acceptance box ticked; review → approval needs `## Review`. Entering fix past `max_attempts` blocks the task instead (exit 0 with a note).
- `specdev task block <id> --reason "…"` — blocks from any open status for a real obstacle (not for waiting on review or merge). The user decides where it goes next with `advance --to`.
- `specdev task drop <ids...> --reason "…" [--dry-run]` — closes tasks that won't be done (superseded, duplicate, out of date) from any open status, blocked included: logs `dropped: <reason>`, sets status `dropped`, moves each file to `specs/tasks/done/`, regenerates `_index.md` (listed under Dropped). No gates and no `CHANGELOG.md` entry. All tasks are checked before any is written. Run it only when the user decided to drop the task; never block a task as a stand-in.
- `specdev task done <ids...> [--approval "<confirmed string>"] [--dry-run]` — closes accepted tasks from approval. With `--approval`, a task still in `ready` or in-progress first walks to approval with every gate checked and every step logged, as `advance --to approval` does; without it, only tasks in approval close, and draft and blocked never walk. Then it logs the approval, moves each file to `specs/tasks/done/`, writes a dated `CHANGELOG.md` entry from its `## Summary`, regenerates `_index.md`. All tasks are checked before any is written. Refused while `## Manual checks` has unticked boxes or `## Summary` is missing. `--dry-run` shows what would close, or why not, and writes nothing. Never touches git.

## Server commands

Need a running `specdev-server` (the service commands are always built; `--no-default-features` only turns off the herdr workspace). When it isn't running, they exit 1 with the command that starts it (`specdev service start`). Each call sends the current directory so the server knows the project; `stats` and `msg` need the project to be trusted (`specdev init`), and `msg` needs the server's `SURREALDB_*` settings and the schema applied (`surrealkit sync`, see `docs/server.md`).

- `specdev service start` — starts `specdev-server` in the background and waits until it answers; prints version, device, and the log path (`~/.specdev/logs/server.log`). Already running: says so, exit 0. The binary is `SPECDEV_SERVER_BIN`, else the one next to `specdev`, else on `PATH`.
- `specdev service stop` — asks the server to shut down and waits until its socket is gone. Not running: says so, exit 0. Other projects and agents share the server: stop it only when the user asks.
- `specdev service status` — server version, model state and device, decide queue, this directory's project, and cache counts (projects, files, functions).
- `specdev stats [PATHS...]` — per-function stats for Rust sources: complexity, nesting, length, first line. Paths are files or directories inside the project, relative to the current directory; no path means the current directory. Directories are walked for `.rs` files, skipping `target/`, dot-directories, and symlinks. The server parses and caches per file; the CLI flags hotspots against `[stats.rust]` in `specdev.toml`. Hotspots and parse errors are findings, not failures; a path outside the project or a missing one is an error.
- `specdev decide` — reads `{"state": "…", "questions": {…}}` on stdin (boolean, choice, or score questions; 1 to 8 per request) and prints probabilities, the top answer, and confidence per question. A full queue is retried automatically (up to 10 times, 1 s apart). Answers are advisory: they never approve, block, or change anything. See the `decide` skill for the request format.

## Mailbox

`specdev msg` passes prompts, reports, questions, and answers between agents through the task store; a thread is the mailbox. Every command calls as a named agent: `--as <name>` (`[a-z0-9-]{1,32}`, such as `orch`, `coder`, `coder-2`), or `SPECDEV_AGENT` when the flag is not given. `orch` reads and writes every thread and is the only one who closes them; any other name sees only the threads it is in, and anything else is "not found". Needs the running server, a trusted project, and the store with its schema (`docs/server.md`).

- `specdev msg send --to <NAME> (--thread <TID> | --subject "<S>" [--task <REF>]) [--kind <K>] [--body "<TEXT>"]` — starts a thread (with `--subject`, and `--task` naming a task id or a track unit), or posts into `--thread`. The recipient joins the thread. Prints `<MID> in <TID>`.
- `specdev msg reply <MID> [--kind <K>] [--body "<TEXT>"]` — answers the message in its thread, to its sender. Prints `<MID> in <TID>`.
- `specdev msg show <MID>` — prints the thread header (subject, task, participants, message count), the message line, and the body; marks the message seen.
- `specdev msg thread <TID> [--last <N>]` — prints the header, one line per message (all, or the last N), then the bodies of the messages not seen yet; moves the cursor, so the next call shows only what is new.
- `specdev msg inbox [--wait <SECS>]` — one line per open thread with unseen messages: `<TID>: 2 new, latest <MID> (<subject>; task <ref>; <other participants>)`, or `nothing new`. `--wait` (0 to 3600) keeps asking once a second until something arrives; use it to block until a reply lands. Your own messages never count as new.
- `specdev msg close <TID>` — closes the thread. `orch` only.

The body comes from `--body` or from stdin (a heredoc or a pipe; trailing whitespace is dropped); a terminal refuses to wait for one. Kinds: `prompt` (default for `send`), `report` (default for `reply`), `question`, `answer`, `note`. A body is at most 2,000 characters; a longer one is refused with a hint to put the long text in a file and send the path. Output is one line per item and one line on success; `--format json|toon` prints the server's records with each message's local time as `time`. When an orchestrator hands you a message id, read it with `msg show`, then answer with `msg reply`.

## Issues (tasks in the store)

`specdev issue` works on tasks kept in the task store, beside the Markdown tasks of `specdev task`. Ids are 4 characters (`k7f3`). The caller is `--as <NAME>`, else `SPECDEV_AGENT`, else `operator`. Needs the running server, a trusted project, and the store with its schema.

- `specdev issue new "<TITLE>" --kind <bug|feature|chore|research|maintenance> [--priority p0..p3] [--risk safe|needs-approval|destructive] [--label L]... [--scope PATH]... [--parent ID] [--source S] [--goal T] [--plan T] [--acceptance T]` — prints `<ID> created: <title>`; the task starts as `draft`, version 1.
- `specdev issue list [--status S] [--kind K] [--priority P] [--label L] [--assignee A]` — one line per task, newest change first.
- `specdev issue show <ID> [--field NAME]...` — header, metadata (version included), text fields, links; `--field` prints only those values.
- `specdev issue brief <ID> [--last N]` — what a worker needs: header, goal, plan, acceptance, scope, links, the last N comments. Read this first when handed a task id.
- `specdev issue set <ID> --version <N> [field flags]` — changes only the fields given (`--label`/`--scope` replace the list); also `--assignee`, `--review`, `--summary`.
- `specdev issue move <ID> <STATUS>[/<STAGE>] --version <N>` — any status; a stage only with `in-progress`.
- `specdev issue comment <ID> [--kind comment|report|review|remark|approval] [--body T]` — appends to the timeline (stdin when no `--body`, at most 4,000 characters); no version needed.
- `specdev issue link <ID> <blocks|relates|duplicates> <OTHER> --version <N> [--remove]`.
- `specdev issue log <ID>` — the timeline, one line per event.

`set`, `move` and `link` refuse a stale version with `<ID>: stale version 3, current is 5; re-read with issue show`: read the task again, then retry with the current version; never guess it. Text values may start with `-`.

## Call log

Every `specdev` call, `specdev-server` request and mail write is appended as one event envelope to `~/.specdev/logs/calls-YYYY-MM.jsonl`: kind, actor, session, project, request id, outcome, duration, a one-line summary, and per-kind `data` (arguments, exit code or HTTP status). Message bodies and `decide` input are logged as their length; other prose arguments in full. The server copies the events into its `event` table; `specdev events reindex` rebuilds it. The operator uses it to study how agents use specdev. It never changes a command's output or exit code. Off with `SPECDEV_CALL_LOG=0` or `[log] calls = false`; that is the user's decision, not yours.

## Environment

- `SPECDEV_HOME` — moves `~/.specdev` (trust file, server socket, call log).
- `SPECDEV_SERVER_SOCKET` — the server's socket path (default `$SPECDEV_HOME/specdev-server.sock`).
- `SPECDEV_SERVER_BIN` — the server binary `service start` runs.
- `SPECDEV_SESSION` — names the session in the call log; default is the project directory. Also sent to the server.
- `SPECDEV_AGENT` — the agent's name for `specdev msg` when `--as` is not given.
- `SPECDEV_CALL_LOG` — `0` turns the call log off.

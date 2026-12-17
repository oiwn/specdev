# specdev CLI reference

Every command and flag of the `specdev` CLI, for agents. `SKILL.md` says when to use them; this file says exactly how. If something here disagrees with `specdev <command> --help`, the help text wins: tell the user, the reference is stale.

## Conventions

- Run every command from the project root (the directory holding `specs/` and `specdev.toml`). Tasks and the caller's project identity use that root's trusted slug; mail addresses qualify names with a project slug.
- Stored tasks, projects, and mail need a running `specdev-server`. Start it with `specdev service start`. By default it keeps them in an embedded store in `~/.specdev/db`; a remote SurrealDB is the advanced setup in `docs/server.md`.
- `--format text|json|toon` works on every command; default `text`. Use `json` or `toon` when you parse the output. `init`, `skill`, and `tui` accept only `text`.
- Exit codes: `0` success; `1` error, refusal, or `check`/`fmt --check` failure. Errors go to stderr as `error: …`.
- Task ids are four lowercase base32 characters (`a-z2-7`), such as `k7f3`, unique within one project. Every task command accepts an id or the task's project-scoped slug. Task slugs are 5–40 lowercase letters and digits with single hyphens between nonempty parts, such as `sync-pi-store`; choose 2–4 words describing the work, not its number. Project slugs are 1–32 lowercase letters, digits, or hyphens, without edge hyphens. Mail ids are `t` or `m` plus five base32 characters.
- `task --as <name>` names the actor; otherwise `SPECDEV_AGENT`, otherwise `operator`. Every `msg` command needs `--as <name>` or `SPECDEV_AGENT`; there is no default. Names match `[a-z0-9-]{1,32}`.
- Writes that name a version refuse a stale one with the current version. Re-read with `task show`, then retry; never guess. `task edit` and `tick` retry once after a write conflict by re-reading and reapplying the exact change.
- specdev never runs project commands (tests, builds, lints), never writes to git, and never launches agents. The herdr workspace commands are the documented exception; you run the project checks yourself.

## Setup and skill

- `specdev init [-y|--yes]` — creates missing scaffold files: `specs/` (overview, ctx, roadmap, ideas, cleanup), `specdev.toml`, root `CHANGELOG.md`, and the managed specdev section in `AGENTS.md`. It creates no task directory and no task files. Existing files are kept; safe to re-run. In a git root it offers to trust the project for `specdev-server` (`~/.specdev/trusted.toml`); without a terminal it prints a hint instead. The project slug is the folder name. `-y` trusts without asking: never pass it unless the user tells you to.
- `specdev skill install [--local]` — installs the bundled skills (this one, `decide`, `code-health`, and with the default `herdr` feature `orchestrator`, `crew`, `workspace`). `--local` installs into the project's `.agents/skills/`; without it, globally. Overwrites installed files with the bundled version. With `--local` in a git repository, it also adds specdev's exceptions to `.agents/.gitignore` when that file ignores the installed skills (a `# BEGIN specdev` block specdev owns); the rest of the file stays as it is.
- `specdev skill update` — after the CLI is upgraded, brings the bundled skills to its version in each scope where any of them is installed (`~/.agents/skills/` and the project's `.agents/skills/`), and reports each skill as `skill install` does; any other scope is `not installed, skipped`. Writes only the bundled skills: other skills in those folders, and other files inside a bundled skill's folder, stay as they are. Sees to the project's `.agents/.gitignore` as `skill install --local` does.
- `specdev skill check` — reports whether each installed skill is current, stale (older specdev), or modified. Fix with `specdev skill update`; never hand-edit an installed skill. `specdev check` says the same for the project's local skill (`skill-stale`).

## Inspecting specs

- `specdev check [--verbose] [--task <ID|SLUG>]` — validates local spec, track, quality, and formatting rules, plus the local skill. Errors exit 1; warnings do not. `--verbose` lists every size warning instead of summarizing those for unchanged files. Run it once per logical step, not after every state command.
- With the server up, `check` also compares git changes with the scope and baseline of every stored task in progress (every task in approval when none is), checks `ctx.md` task references, and checks remarks in stored bodies. A changed path is fine when any of those scopes covers it; one that none covers is `out-of-scope`, reported against every active task and naming any other open task whose scope has it. `--task` guards with that one task's scope and baseline alone, whatever its status; an unknown id or slug is refused. If the store cannot be reached, it warns `store-unreachable` and skips those store checks; the local checks still run.
- `specdev status` — health summary: open remarks, ctx progress, open tracks with their current unit, whether `specdev-server` is up, ctx warnings, and an archive nudge (a nudge means ask the user, not archive).
- `specdev scan` — `^^^` remarks across top-level `specs/*.md` and open tracks, open versus resolved (`&&&` answered). Stored task remarks are checked by `specdev check` with the server up.
- `specdev list [--stats]` — spec files with header and size. `--stats` adds headings, checkboxes, remarks, words, code blocks, and tables per file.
- `specdev fmt [FILES...] [--check]` — normalizes Markdown in `specs/*.md` and open tracks: joins hard-wrapped paragraphs, `-` bullets, and one blank line around headings. Code, tables, links, and `^^^`/`&&&` lines stay as written. Explicit FILES must be inside that set; anything else is refused before any write. `--check` writes nothing and exits 1 if a file would change.
- `specdev tui` — opens the interactive spec, track, and stored-task viewer. It takes no flags and requires text output.

## Tracks

A track is `specs/tracks/<slug>.md`: plain Markdown you edit, open while the file is in that folder. Only `track checkpoint` writes it, and only the `## Checkpoints` section.

- `specdev track new <slug>` — creates the file from the template (Goal, State, Decisions, Units, Acceptance pre-filled with the project defaults, Learned, Checkpoints). Refused if it exists. Only when the user asks for a track.
- `specdev track list` — open tracks: current unit (the first `###` under `## Units`), units left, last checkpoint.
- `specdev track show <slug>` — goal, current unit with its checkbox progress, later units, Acceptance progress, open `^^^` count, the last three checkpoints, and the next step.
- `specdev track checkpoint <slug> "<summary>"` — adds `- YYYY-MM-DD — <summary>` at the top of `## Checkpoints` and a `CHANGELOG.md` entry (a day's checkpoints of one track share one entry while it is the newest). One line, no gates: run the Acceptance and update the track first. Never touches git.

## Tasks

A stored task has command-owned fields and one Markdown body in SurrealDB. There is no task file, frontmatter, `## Log`, index, or archive directory. Every task command needs the server. `specdev issue` is a hidden alias for `specdev task` for one release; use `task`.

The body has no title or metadata block. `task new` creates the configured required sections and fills `## Acceptance` from `[acceptance] default`. Body edits are refused if they break `[task] required_sections` or `[task] optional_sections`, contain YAML frontmatter or a `# Task:` title, or exceed 65,536 characters. Required sections default to `## Plan` and `## Acceptance`; the default optional sections are `## Summary`, `## Manual checks`, `## Context`, `## Findings`, `## Review`, and `## Spec updates`.

- Kinds: `bug`, `feature`, `chore`, `research`, `maintenance`.
- Statuses: `draft`, `ready`, `in-progress`, `approval`, `done`, `blocked`, `dropped`. Only `in-progress` has a stage: `implement`, `verify`, `review`, or `fix`.
- Priorities: `p0`, `p1`, `p2`, `p3`; `new` defaults to `p2`. Risks: `safe`, `needs-approval`, `destructive`; `new` defaults to `safe`.
- A malformed id or an id outside the current project is `not found`. Labels and assignees use the same name shape as agents. Titles are nonempty and at most 200 characters.

### Reading and writing a task

- `specdev task new "<TITLE>" --slug <SLUG> --kind <K> [--priority <P>] [--risk <R>] [--label <L>]... [--parent <ID>] [--source <S>] [--scope <PATH>]... [--body <TEXT> | --body-file <PATH|->]` — creates a draft at version 1 and prints `<ID> created: <title>`. `--slug` is required and checked locally: 5–40 lowercase letters and digits with single hyphens between nonempty parts, such as `sync-pi-store`. Without a body flag it uses the project template; `--body-file -` reads stdin. The two body flags conflict. A parent must have a valid task id shape. A `--scope` entry's files are synced at once (see "Parallel tasks"). Create a task only when the user asks.
- `specdev task show <ID|SLUG> [--field <NAME>]...` — prints the header, version, links, and stored body, or only the named field values. The status line includes `id · slug`; `--field slug` prints the readable name, and an `owner: <name>` line shows the assignee when the task has one. Unknown field names are refused.
- `specdev task list [--status <S>] [--kind <K>] [--priority <P>] [--label <L>] [--assignee <A>]` — one line per matching task, newest change first, with slug and owner columns after the id (`-` for an old task without a slug, or a task without an owner). Filters combine with AND; invalid enum values or malformed label/assignee filters are refused.
- `specdev task edit <ID> --version <N> (--old <TEXT> --new <TEXT>)...` — applies ordered exact-match replacements to the body. Each pair needs one nonempty `--old` that matches exactly once in the text produced by the preceding pairs; unmatched or duplicate text is refused. The result must satisfy the body contract, and the version must still be current.
- `specdev task tick <ID> <SECTION> <N> [--undo]` — ticks or unticks the 1-based checkbox in `## <SECTION>`, preserving every other byte. A missing section, index `0`, or an index past the section's checkboxes is refused. No version flag is needed.
- `specdev task set <ID|SLUG> --version <N> [--title <T>] [--kind <K>] [--priority <P>] [--risk <R>] [--label <L>]... [--assignee <A>] [--parent <ID>] [--source <S>] [--body <TEXT>]` — patches only the supplied fields. Repeated `--label` values replace the label list; `--body` replaces the complete body and must satisfy the body contract. An empty patch, invalid field value, or stale version is refused. Scope has its own command. Name an old task once, or rename a task, with `specdev task set <ID|SLUG> slug <SLUG> --version <N>`; the new slug uses the same locally checked format as `task new --slug`.
- `specdev task comment <ID> [--kind <comment|report|review|remark>] [--body <TEXT>]` — appends a comment-like event; the default kind is `comment`. The body comes from `--body` or stdin, must not be blank, and is limited to 4,000 characters. A terminal with no `--body` refuses to wait for input. No version is needed.
- `specdev task link <ID> <blocks|depends|relates|duplicates> <OTHER> --version <N> [--remove]` — adds or removes a directed relationship between two tasks in the same project. Self-links, unknown tasks, duplicate existing links, and stale versions are refused.
- `specdev task log <ID>` — the task history, one compact line per event, oldest first.
- `specdev task brief <ID> [--last <N>]` — the task, links, and recent comment-like events a worker needs. `--last` limits the comments in text output; read this first when handed a task id.

### Scope, approval, and movement

- `specdev task approve <ID>` — marks a draft approved after the user approved it in chat. Only a draft can be approved; approving again is harmless. The user can instead press `a` on the draft in `specdev tui`, which records the same approval; then don't run this command. Run it only when the user actually approved.
- `specdev task scope <ID> add <PATH>... --reason "<WHY>"` — adds project-relative paths to an open task's scope. Existing additions are skipped. The files the new scope covers are synced (see "Parallel tasks").
- `specdev task scope <ID> rm <PATH>... --reason "<WHY>"` — removes paths from an open task's scope; every removal must already be present. The files are synced again. Paths must be relative, at most 512 characters, and cannot contain `, ` or ` — `. Reasons must be one nonempty line of at most 4,000 characters. Done, dropped, and blocked tasks refuse scope changes.
- `specdev task advance <ID> [--to <TARGET>] [--overlap "<REASON>"]` — takes the next happy-path step, makes a direct legal move, or walks forward through later happy-path positions. Targets are `draft`, `ready`, `approval`, `implement`, `verify`, `review`, and `fix`; a stage may also be written in full as `in-progress/<stage>`. Bare `in-progress` is invalid. `blocked`, `done`, and `dropped` are decisions made by `block`, `done`, and `drop`, not by `advance`.
  - Without `--to`: draft → ready → in-progress/implement → verify → review → approval; fix → verify. Approval, blocked, done, and dropped have no default next step.
  - A forward walk checks and logs every step. A failed gate writes none of that step; earlier successful steps remain. It works from `ready` or an in-progress stage, never out of draft, and never chooses a decision branch such as verify → fix.
  - Draft → ready needs approval and no open `^^^` remarks. Implement → verify needs every Plan box ticked. Verify → review needs every Acceptance box ticked. Review → approval needs prose in `## Review`.
  - The server refuses illegal moves, a start past `[pipeline] max_in_progress`, a start whose files overlap an in-progress task's without a reason (see "Parallel tasks"), and draft → ready without recorded approval. Tasks in approval do not count toward the limit. Only verify → fix counts as a repair attempt. Past `[pipeline] max_attempts`, the server blocks the task instead of moving to fix and the command exits 0 with an explanatory note.
  - From blocked, the user chooses `--to draft`, `--to ready`, or an in-progress stage. From approval, use `--to fix` for a revision or `done` to accept the result.
- `specdev task block <ID> --reason "<WHY>"` — blocks an open task for a real obstacle. The reason must be one nonempty line of at most 4,000 characters. Waiting for review, acceptance, merge, or deploy is not a blocker. Done, dropped, and already-blocked tasks refuse another block.
- `specdev task drop <ID>... --reason "<WHY>" [--dry-run]` — marks work that will not be done as dropped, with no CHANGELOG entry. Works from any open status or blocked; done and dropped tasks are refused. Duplicate ids are refused. Every task is checked before any is written. The reason follows the same single-line limit. Run it only when the user decided to drop the work.
- `specdev task done <ID>... [--dry-run]` — records acceptance, closes tasks in the store, and writes one CHANGELOG entry per task from its one-line `## Summary`. Run it only after the user accepted the result. Ready and in-progress tasks first walk to approval with every gate checked; draft, blocked, and dropped tasks are refused. An already-done task is accepted so a missing CHANGELOG entry can be restored. Unticked `## Manual checks`, a missing Summary, duplicate ids, or any failed gate refuses the batch before any close. `--dry-run` shows the planned closes and CHANGELOG update without writing. Never touches git.

### Parallel tasks

Several tasks of one project may be in progress at once: at most `[pipeline] max_in_progress` (0, the default, is unlimited; 1 is one at a time). Tasks in approval never count. Everything runs in one working tree; the files keep the tasks apart.

- **Owner.** A start (ready → in-progress) sets the task's `assignee` to the actor (`--as`, else `SPECDEV_AGENT`, else `operator`) when it has none, and logs an `owner` event. A start never replaces an owner: hand a task over with `task set --assignee`. Other actors are not refused; the timeline records who acted.
- **The task → files graph.** The store keeps, per task, the repository files its scope covers. The server can't see the repository, so the CLI builds the set: every tracked or untracked-but-not-ignored file that a scope entry covers, plus each plain entry that covers none because the task plans to create it; a glob that matches nothing names no file. The whole set replaces the stored one at `task new --scope`, `task scope add|rm`, the start, and before `task conflicts` and `task next` for every open task, so a stale set never decides anything. A set that can't be sent is a warning (`files of `<ID>` not synced: …`, or `task files not synced: not inside a git work tree`) and the stored set is read instead; a start whose sync the server refused does not go ahead. One task names at most 10,000 files.
- **Overlap.** A start whose files overlap an in-progress task's is refused with the tasks and the shared paths, as in `the task's files overlap tasks in progress: a2b3 (src/lib.rs); start again with --overlap "<reason>" to record why`. `--overlap "<REASON>"` (one nonempty line, at most 4,000 characters) lets it start and logs an `overlap` event with the reason on the started task and on each task it overlaps; without an overlap nothing is logged. The limit is checked first, so a reason is no way past a full `max_in_progress`.
- `specdev task next` — the ready tasks, grouped for an orchestrator. A first line `in progress: <ID> (<owner>)` lists what runs. `can start together: <ids>` are ready tasks that share no file with each other, in priority order (`p0` first). `after them: <id> (<why>)` holds the rest, because it `shares <path> with <id>` in that set or because `max_in_progress is <N>`. `<id> waits for <ids>` means its `depends` links point at tasks that aren't done; `<id> shares <path> with <id> (in progress)` means a running task holds one of its files. With no ready task it prints `no ready tasks`. `--format json|toon` gives the same sets as `in_progress`, `can_start`, `after`, `waits`, and `overlaps`, each task a short record (`id`, `slug`, `title`, `priority`). It is advice only: `depends` links and conflicts between ready tasks shape the suggestion and never refuse a start.
- `specdev task conflicts [<ID|SLUG>]` — one line per pair of open tasks (neither done nor dropped) that plan to change the same file, `<a> ↔ <b>: <paths>`, or `no conflicts`. With a task, only the pairs that include it. Unlike `next`, it lists every open pair, drafts included, so a clash shows before either task starts.

## Projects

Stored projects are records keyed by slug in the same SurrealDB store. A project's slug is its folder name, and the server ensures its project record on first use if none exists. Project commands need the server and a trusted caller root; list is global, while show and set can name any stored project.

- `specdev project list` — every stored project, ordered by slug, one line each.
- `specdev project show [<SLUG>]` — one stored project; the default is the current project's slug. Invalid slugs and unknown projects are refused.
- `specdev project set [<SLUG>] [--name <NAME>] [--description <TEXT>] [--status <active|paused|archived>] [--remote <URL>]` — patches the supplied metadata on one project; the default is the current project. At least one field is required. Names are nonempty and at most 200 characters, descriptions at most 20,000, and nonempty remotes at most 2,000; `--remote ""` clears it. Invalid slugs, empty patches, invalid values, and unknown projects are refused. The slug changes only with `project rename`.
- `specdev project rename <OLD> [<NEW>]` — after the project folder was renamed, moves the stored project, its tasks, and its mail from `<OLD>` to `<NEW>` (default: the current folder's slug) in one transaction, then points the trust entry at the current folder. It shows the counts and asks for confirmation in a terminal; without one it refuses. Never run it yourself: tell the user the command when tasks vanished after a folder rename.

## Server commands

The service commands are always built; `--no-default-features` only turns off the herdr workspace. When the server is not running, client commands exit 1 with the command that starts it (`specdev service start`). Each call sends the current directory so the server knows the project.

- `specdev service start` — starts `specdev-server` in the background and waits until it answers; prints version, device, and the log path (`~/.specdev/logs/server.log`). Already running: says so, exit 0. The binary is `SPECDEV_SERVER_BIN`, else the one next to `specdev`, else on `PATH`.
- `specdev service stop` — asks the server to shut down and waits until its socket is gone. Not running: says so, exit 0. Other projects and agents share the server: stop it only when the user asks.
- `specdev service restart` — stops the running server as `stop` does, then starts one as `start` does. Run it after a new `specdev-server` was installed: a running server keeps the code it started with until it restarts. With no server running it only starts one and says so. Text: `specdev-server <version> restarted on <socket>`; JSON: `state` is `restarted` or `started`. Like `stop`, it interrupts everyone who shares the server: run it only when the user asks.
- `specdev service status` — server version, model state and device, decide queue, this directory's project, and cache counts (projects, files, functions). When the server's binary was replaced since it started (after an install), the last line is `specdev-server was reinstalled after it started; run specdev service restart`; tell the user, and run the restart once they ask.
- `specdev service health` — checks both the server and the remote store; exits non-zero unless both are connected. It ends with the same line for a reinstalled server; that alone does not change the exit status.
- `specdev service export [--all | --project <SLUG>] [-o <FILE>]` — writes a portable JSON backup of the current project, every stored project with `--all`, or one stored project by slug with `--project`. `--all`, `--project`, and `import` work from any folder, the home directory included; only the plain export needs the current folder to be a trusted project. The two flags cannot be combined; an unknown slug is 404. Without `-o`, pretty-printed JSON goes to stdout; with `-o`, the file is replaced atomically and text output is a one-line count summary. The document preserves project, task, event, link, thread, message, and cursor rows, including task/event/cursor keys and link endpoints. It leaves out the task → files graph; the next sync (a start, `task conflicts`, `task next`) rebuilds it. `--format json` prints the document itself.
- `specdev service import <FILE|-> [--dry-run] [--replace]` — restores a backup from a file or stdin (`-`). `--dry-run` validates and reports counts without writing; `--replace` overwrites matching record keys, a project's metadata included. A project the store already has is kept as it is and only its rows are imported beside what is there; the line ends `existing project kept`. Any other clash refuses the import and names the first existing key, and nothing is written. Text output has one count line per project; `--format json` prints the server's reply. Both transfer commands use a ten-minute client timeout. See `docs/server.md` for the store-move recipe.
- `specdev stats [PATHS...]` — per-function stats for Rust sources: complexity, nesting, length, first line. Paths are files or directories inside the project, relative to the current directory; no path means the current directory. Directories are walked for `.rs` files, skipping `target/`, dot-directories, and symlinks. The server parses and caches per file; the CLI flags hotspots against `[stats.rust]` in `specdev.toml`. Hotspots and parse errors are findings, not failures; a path outside the project or a missing one is an error.
- `specdev decide` — reads `{"state": "…", "questions": {…}}` on stdin (boolean, choice, or score questions; 1 to 8 per request) and prints probabilities, the top answer, and confidence per question. A full queue is retried automatically (up to 10 times, 1 s apart). Answers are advisory: they never approve, block, or change anything. See the `decide` skill for the request format.
- `specdev events reindex` — rebuilds the store's `event` table from the JSONL call logs and reports loaded, skipped, and failed counts. Needs the server and store; it changes no command result or task state.

## Mailbox

`specdev msg` passes prompts, reports, questions, and answers between agents through the store. Addresses are `name@slug`; a bare name means the caller's project. A new thread belongs to its recipient's project, and later messages stay there. The project's `orch` reads every thread of its own project and is the only name that can close those threads; participants can read and write their threads from any project. Unknown recipient slugs are refused. A thread's optional task id resolves in the recipient's project.

- `specdev msg send --to <NAME|NAME@SLUG> (--thread <TID> | --subject "<S>") [--task <ID>] [--kind <K>] [--body "<TEXT>"]` — starts a thread with `--subject`, or posts into `--thread`. `--task` names a task id and requires a new thread; it cannot be used with `--thread`. The recipient joins the thread. Prints `<MID> in <TID>`.
- `specdev msg reply <MID> [--kind <K>] [--body "<TEXT>"]` — reads the message, then answers it in its thread to its sender. Prints `<MID> in <TID>`.
- `specdev msg show <MID>` — prints the thread header, the message line, and the body; marks the message seen.
- `specdev msg thread <TID> [--last <N>]` — prints the header, one line per message (all, or the last N), then the bodies of the messages not seen yet; moves the cursor, so the next call shows only what is new.
- `specdev msg inbox [--wait <SECS>]` — one line per open visible thread with unseen messages: `<TID>: 2 new, latest <MID> (<subject>; task <ref>; <other participants>)`, or `nothing new`. `--wait` defaults to 0, accepts 0–3600 seconds, and keeps asking once a second until something arrives; use it to block until a reply lands. Your own messages never count as new.
- `specdev msg close <TID>` — closes the thread. Only the `orch` of the project that owns it may close it; a foreign `orch` cannot.

The body comes from `--body` or from stdin (a heredoc or a pipe; trailing whitespace is dropped); a terminal refuses to wait for one. Kinds: `prompt` (default for `send`), `report` (default for `reply`), `question`, `answer`, `note`. A body must be nonblank and at most 2,000 characters; a subject must be nonempty and at most 200. Posts to a closed thread, inaccessible or unknown ids, invalid addresses, and unknown task references are refused. Output is one line per item and one line on success; `--format json|toon` prints the server's records with each message's local time as `time`. When an orchestrator hands you a message id, read it with `msg show`, then answer with `msg reply`.

## Herdr workspace

These commands exist only with the default `herdr` feature. They read `.ws.ron`; a missing or invalid workspace file, or a herdr failure, is an error. See the `workspace` skill for the file format.

- `specdev ws up [--no-attach]` — builds the configured workspace in `.ws.ron`'s herdr session, then attaches unless `--no-attach` is given. A live workspace is attached to without rebuilding; a stale one is refused so the user can rebuild it deliberately.
- `specdev ws down` — closes the workspace, including its panes and processes.
- `specdev ws status` — shows `.ws.ron` next to the live herdr session, or the configured workspace when herdr is not running.

## Call log

Every `specdev` call, `specdev-server` request, and mail write is appended as one event envelope to `~/.specdev/logs/calls-YYYY-MM.jsonl`: kind, actor, session, project, request id, outcome, duration, a one-line summary, and per-kind `data` (arguments, exit code or HTTP status). Message bodies and `decide` input are logged as their length; other prose arguments in full. The server copies the events into its `event` table; `specdev events reindex` rebuilds it. The operator uses it to study how agents use specdev. It never changes a command's output or exit code. Off with `SPECDEV_CALL_LOG=0` or `[log] calls = false`; that is the user's decision, not yours.

## Environment

- `SPECDEV_HOME` — moves `~/.specdev` (trust file, server socket, call log).
- `SPECDEV_SERVER_SOCKET` — the server's socket path (default `$SPECDEV_HOME/specdev-server.sock`).
- `SPECDEV_SERVER_BIN` — the server binary `service start` and `service restart` run.
- `SPECDEV_SESSION` — names the session in the call log; default is the project directory. Also sent to the server.
- `SPECDEV_AGENT` — the agent's name for `specdev task` and `specdev msg` when `--as` is not given. Mail still refuses a missing name.
- `SPECDEV_CALL_LOG` — `0` turns the call log off.

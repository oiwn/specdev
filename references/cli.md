# specdev CLI reference

Every command and flag of the `specdev` CLI, for agents. `SKILL.md` says when to use them; this file says exactly how. If something here disagrees with `specdev <command> --help`, the help text wins: tell the user, the reference is stale.

## Conventions

- Run every command from the project root (the directory holding `specs/` and `specdev.toml`).
- `--format text|json|toon` works on every command; default `text`. Use `json` or `toon` when you parse the output. `init` and `skill` accept only `text`.
- Exit codes: `0` success; `1` error, refusal, or `check`/`fmt --check` failure. Errors go to stderr as `error: …`.
- Task ids accept the full id (`0007-status-freshness`), the number (`7` or `0007`), or the slug (`status-freshness`).
- Commands that write task files (`task` subcommands except `list`, `show`, and `done --dry-run`; `fmt` without `--check`) wait for each other through a lock on `specs/tasks/`, so several agents in one project folder can run them at once. Every rewrite replaces the file in one step; nobody sees half a file.
- specdev never runs project commands (tests, builds, lints), never writes to git, and never launches agents. You run the commands; specdev checks the ticked boxes.

## Setup and skill

- `specdev init [-y]` — creates the missing scaffold: `specs/` (overview, ctx, roadmap, ideas, cleanup, `tasks/`, `tasks/done/`), `specdev.toml`, root `CHANGELOG.md` and `AGENTS.md` (adds the managed specdev section once). Existing files are kept; safe to re-run. In a git root it asks whether to trust the project for `specdev-server` (`~/.specdev/trusted.toml`); without a terminal it prints a hint instead. `-y` trusts without asking: never pass it unless the user tells you to.
- `specdev skill install [--local]` — installs the bundled skills (this one, `decide`, `code-health`). `--local` installs into the project's `.agents/skills/`; without it, globally. Overwrites installed files with the bundled version.
- `specdev skill check` — reports whether each installed skill is current, stale (older specdev), or modified. Fix with `specdev skill install [--local]`; never hand-edit an installed skill.

## Inspecting specs

- `specdev check [--staged] [--verbose]` — validates task files and their logs, `_index.md`, scope, ctx, size limits, formatting, and the local skill. Errors exit 1, warnings don't. `--staged` checks only staged files against the scope, as warnings (pre-commit hook use). `--verbose` lists every size warning instead of summarizing those for unchanged files. Run it once per logical step, not after every state command.
- `specdev status` — health summary: open remarks, ctx progress, ctx warnings, archive nudge (a nudge means ask the user, not archive).
- `specdev scan` — `^^^` remarks across `specs/` and open task files, open vs resolved (`&&&` answered).
- `specdev list [--stats]` — spec files with header and size. `--stats` adds headings, checkboxes, remarks, words, code blocks, and tables per file.
- `specdev fmt [FILES...] [--check]` — normalizes Markdown in `specs/*.md` and open task files: joins hard-wrapped paragraphs, `-` bullets, one blank line around headings. Code, tables, links, and `^^^`/`&&&` lines stay as written. Explicit FILES must be inside that set; anything else is refused before any write. `--check` writes nothing and exits 1 if a file would change.

## Code stats

- `specdev stats [PATHS...]` — per-function stats for Rust sources: complexity, nesting, length. Directories are walked for `.rs` files; pass at least one path (no paths gives an empty report). Hotspots and parse errors are findings, not failures. Thresholds come from `[stats.rust]` in `specdev.toml`. Planned: this becomes a call to `specdev-server` in 0.5 and then needs a running server.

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
- `specdev task done <ids...> [--approval "<confirmed string>"] [--dry-run]` — closes accepted tasks from approval: logs the approval, moves each file to `specs/tasks/done/`, writes a dated `CHANGELOG.md` entry from its `## Summary`, regenerates `_index.md`. All tasks are checked before any is written. Refused while `## Manual checks` has unticked boxes or `## Summary` is missing. `--dry-run` shows what would close, or why not, and writes nothing. Never touches git.

## Server commands

Need the `service` cargo feature (on by default) and a running `specdev-server`. The CLI never starts the server; when it isn't running, these exit 1 with the command that starts it (`specdev-server serve`). Each call sends the current directory so the server knows the project; the project must be trusted (`specdev init`).

- `specdev service status` — server version, model state and device, decide queue, this directory's project, and cache counts.
- `specdev decide` — reads `{"state": "…", "questions": {…}}` on stdin (boolean, choice, or score questions; 1 to 8 per request) and prints probabilities, the top answer, and confidence per question. A full queue is retried automatically (up to 10 times, 1 s apart). Answers are advisory: they never approve, block, or change anything. See the `decide` skill for the request format.

## Call log

Every `specdev` call and every `specdev-server` request is appended as one JSON line to `~/.specdev/logs/calls-YYYY-MM.jsonl`: full arguments including prose, the `decide` request, exit code or HTTP status, error or refusal text, duration, and session. The operator uses it to study how agents use specdev. It never changes a command's output or exit code. Off with `SPECDEV_CALL_LOG=0` or `[log] calls = false`; that is the user's decision, not yours.

## Environment

- `SPECDEV_HOME` — moves `~/.specdev` (trust file, server socket, call log).
- `SPECDEV_SERVER_SOCKET` — the server's socket path (default `$SPECDEV_HOME/specdev-server.sock`).
- `SPECDEV_SESSION` — names the session in the call log; default is the project directory. Also sent to the server.
- `SPECDEV_CALL_LOG` — `0` turns the call log off.

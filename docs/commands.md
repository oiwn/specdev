# CLI commands and task workflow

Run commands from your project root. Use `specdev --help` or `specdev task <command> --help` for all arguments. Task IDs accept the full ID, a number (`7`), or a slug.

## Setup

```sh
specdev init
specdev skill install --local
specdev skill check
specdev skill update       # after upgrading the CLI: refresh the installed skills
```

`init` creates missing spec files, `specdev.toml`, and root `CHANGELOG.md` and `AGENTS.md`. Existing files are preserved; the managed specdev section in `AGENTS.md` is added only once. Re-run `init` to restore missing scaffold files.

When the directory is a git root that `specdev-server` doesn't trust yet, `init` asks `Trust <root> for specdev-server? [y/N]`; y records it in `~/.specdev/trusted.toml` (created on first use; `SPECDEV_HOME` moves it), n writes nothing. `init -y` trusts without asking. Without a terminal and without `-y`, `init` prints a hint instead of asking, and an already trusted project is not asked again. See [Project identity](server.md#project-identity).

Omit `--local` to install skills globally. `skill install` installs the bundled skills (the main skill plus `decide`, `code-health`, `orchestrator`, `crew`, and `workspace`) and reports each as installed, updated, or unchanged, with its version.

Inside a git repository, `skill install --local` and `skill update` also keep the installed skills visible to git when `.agents/.gitignore` ignores them (a plugin manager can leave a bare `*` there). They add exceptions for the bundled skills in a `# BEGIN specdev` to `# END specdev` block that specdev owns and rewrites in place; every other line of the file stays as it is, and the report says so in one line. Nothing happens when the file is missing, already lets the skills through, or when a root `.gitignore` ignores `.agents/` as a whole, which can't be undone from inside.

After upgrading the CLI, run `specdev skill update` instead of reinstalling by hand. It brings the bundled skills to the installed CLI's version in each scope where any of them is installed (global, local, or both), reports each skill as `skill install` does, and answers `not installed, skipped` for the other scopes. It writes only the bundled skills: other skills in the same folders, and other files in a bundled skill's folder, are left alone. `skill check` reports each installed skill as up to date, needs update (missing, stale, or modified files), or not installed, and prints the command that fixes it. The main skill follows the Agent Skills format and includes examples and a configuration reference.

To install the CLI from a checkout, run `cargo install --path .`. Default workspace builds select the CLI; its spec workflow needs neither the server nor an API key. Service commands are always built and need a running `specdev-server` only when invoked. `--no-default-features` disables the herdr workspace, not the service commands.

## Server commands

These talk to `specdev-server` over its user-only Unix socket (see [server setup](server.md)). `service start` runs it in the background; the other commands need it running and otherwise exit 1 with the command that starts it. Each call sends the current directory, so the server knows the project.

```sh
specdev service start                   # run specdev-server in the background
specdev service status                  # server version, decider, queue, this project, cache
specdev service health                  # server + remote store; non-zero if either is unavailable
specdev stats src                       # per-function Rust complexity, nesting, and length
specdev decide --format toon < q.json   # advisory hosted-Jev answers for a JSON request
specdev msg inbox --as orch --wait 60   # threads with messages you haven't seen (see Mailbox)
specdev service stop                    # shut the server down
```

`service health` prints one line for the server and one for the store. The store line says `connected` with the SurrealDB version and round-trip time, `unconfigured` when the `SURREALDB_*` settings are missing, or `error` with the failure. It exits non-zero unless both are connected; with no server it prints one line naming `specdev service start`. `--format json` returns the same component states, including when the server is absent.

`stats` takes files or directories inside the project, relative to the current directory (default: the current directory). The server parses and caches the metrics per file; the CLI flags hotspots against `[stats.rust]` in `specdev.toml` and prints them as `name:line`. Hotspots are inspection candidates, not automatic refactoring decisions; they and parse errors never fail the command. The project must be trusted (`specdev init`).

`decide` reads `{"state": "...", "questions": {...}}` on stdin (boolean, choice, or score questions) and prints probabilities, the top answer, and confidence per question. The server sends them to hosted Jev; its key comes from `.env` in the directory where `specdev service start` ran or from `~/.specdev/.env`, so without one the server answers `decider_unconfigured`. A full queue is a "busy; retry later" error. Decisions are experimental and advisory only: they never approve or change tasks, and we are still finding where they fit into the workflow.

### Mailbox

`specdev msg` is how agents talk to each other through the task store; threads are the mailboxes (see [mailbox](server.md#mailbox)). Every command calls as a named agent: `--as <name>`, or `SPECDEV_AGENT` when the flag is not given. `orch` is the orchestrator: it reads and writes every thread and is the only one who closes them. Any other name sees only the threads it is in.

```sh
specdev msg send --as orch --to coder --subject "Unit 2" --task task-store/2 --body "implement unit 2"
echo "done" | specdev msg reply --as coder m7ubnt
specdev msg show --as coder m7ubnt
specdev msg thread --as orch tqqgjv --last 5
specdev msg inbox --as orch --wait 600
specdev msg close --as orch tqqgjv
```

- `send --to <name>` starts a thread with `--subject "<s>"` and an optional `--task <ref>` (a task id or a track unit), or posts into `--thread <tid>`. It prints `<mid> in <tid>`. The recipient joins the thread.
- `reply <mid>` answers a message in its thread, to its sender.
- `show <mid>` prints the thread header (subject, task, participants, message count), the message line, and the body; it marks the message seen.
- `thread <tid> [--last N]` prints the header, one line per message, then the bodies of the messages not seen yet, and moves the cursor: the next `thread` prints only what is new.
- `inbox [--wait <secs>]` prints one line per open thread with unseen messages, `<tid>: 2 new, latest <mid> (<subject>; task <ref>; <other participants>)`, or `nothing new`. With `--wait` (0 to 3600 seconds) it keeps asking the server, once a second, until something arrives or the time is up; Ctrl-C ends it. A reader's own messages never count as new.
- `close <tid>` closes a thread (`orch` only); a closed thread can still be read.

The body comes from `--body`, or from stdin when the flag is omitted (a heredoc, a file, a pipe); its trailing whitespace is dropped. `--kind` is `prompt` (the default for `send`), `report` (the default for `reply`), `question`, `answer`, or `note`. A body is at most 2,000 characters: a longer one is refused with a hint to put the long text in a file and send the path. Every command prints one line per item and one line on success; `--format json|toon` prints the server's records, with each message's local time added as `time`.

## Tracks

A track is a continuous task: ongoing work in one area kept in one plain Markdown file, `specs/tracks/<slug>.md`, that the agent rewrites in place. It has no frontmatter, stages, or scope. The agent works the first unit under `## Units`, runs the shared `## Acceptance`, updates the file, records a checkpoint, and stops for your check and commit. A track is open while its file is in `specs/tracks/`; close one by moving or deleting the file.

```sh
specdev track new socket-service                          # scaffold the file
specdev track list                                        # open tracks, current unit, last checkpoint
specdev track show socket-service                         # goal, progress, recent checkpoints, next step
specdev track checkpoint socket-service "socket bound"    # dated line + CHANGELOG entry
```

`track checkpoint` is the only command that writes a track, and only its `## Checkpoints` section; it has no gates. `check`, `fmt`, `scan`, and `status` cover open tracks. Use tasks for a single change that needs its own approval; a task can run alongside a track.

## TUI

```sh
specdev tui
```

The interactive viewer browses the specs, tasks, and tracks in the project and adds one-line `^^^` remarks on the selected block. It needs a terminal and writes only remarks; task state still goes through commands.

- `Tab` switches the files and view panes; `↑`/`↓` or `j`/`k` move, and `PgUp`/`PgDn` page.
- `→`/`l` step from files into the view and then into a list of items; `←`/`h` step back out. `[` and `]` change the group of files; `r`, `t`, and `s` jump to tracks, tasks, and specs.
- `Enter` or `g` focuses the view from the files pane and opens the comment box from the view. `c` comments (reopening an open remark), `e` edits a remark, and `d` folds done items in the files pane or deletes a remark in the view.
- `Esc` keeps a draft or steps back; `q` quits after `y`/`n`, and `Ctrl-C` quits at once.

`[tui]` in `specdev.toml` sets `confirm_delete` and `confirm_quit` and the `[tui.palette]` colors; see [configuration](configuration.md#tui-viewer).

## Crews and workspaces

`.ws.ron` at the project root describes a herdr workspace: tabs, split layouts, the commands each pane runs, and the agents of a crew. `specdev` starts and closes it, and the `orchestrator`, `crew`, and `workspace` skills teach the agents their parts.

```sh
specdev ws up       # build the workspace from .ws.ron and attach
specdev ws status   # compare .ws.ron with what the herdr session holds
specdev ws down     # close every pane and process in the workspace
```

`ws up` starts the herdr session if it is stopped and attaches; when it is already up it only attaches. `ws down` closes every pane and its processes, agents included. `ws status` shows the workspace in `.ws.ron` next to what herdr holds.

- The **workspace** skill covers `.ws.ron`: the session, tabs, layouts, commands, and crew.
- The **orchestrator** skill covers driving workers: short pointer prompts, reading reports from task files, and reviewing and accepting the result.
- The **crew** skill covers a worker's side: the role in `$SPECDEV_SESSION` (`coder`, `tester`, `researcher`), staying in scope, and reporting in the task file.

It requires the `herdr` cargo feature (on by default) and herdr itself. The core CLI remains agent-agnostic; only `ws` assumes herdr.

## Task workflow

The happy path is `draft -> ready -> implement -> verify -> review -> approval -> done`.

1. Create a draft with `specdev task new <slug>`. Declare scope, write the plan and acceptance checks, and review it with the human.
2. The agent proposes a formal approval string (for example `Approved 0007: add search filters; scope src/search.rs.`). Once the human confirms it, record it with `specdev task approve <id> --note "<confirmed string>"`, then advance to ready. Open human remarks prevent this transition.
3. Advance again to implement. One task may be in progress at a time; tasks awaiting final approval do not prevent another from starting.
4. Implement within scope and tick completed Plan items. Add newly needed paths with `task scope` before editing them.
5. Run the Acceptance commands and tick only checks that passed. The agent runs commands; specdev checks the recorded results.
6. Review the diff and write `## Review`. Show the result to the human with a proposed acceptance string (for example `Accepted 0007: search filters by tag and date; excluded: saved searches.`).
7. Resolve any required Manual checks with evidence, then close the task with `specdev task done <id> --approval "<confirmed string>"`. The log records the formal string the human agreed to, not casual chat.

State commands own frontmatter and `## Log`; task prose is preserved. They refuse changes that would introduce task validation errors. Files already changed when implementation begins form a scope baseline; editing them again makes them subject to scope checks.

```sh
specdev task new improve-search
specdev task scope improve-search add src/search.rs --reason "Implement search changes"

# After writing and reviewing the draft
specdev task approve improve-search --note "Approved 0007: add search filters; scope src/search.rs."
specdev task advance improve-search
specdev task advance improve-search

# After implementing, verifying, and writing the review
specdev task advance improve-search --to approval

# After the human accepts the result and manual checks are resolved
specdev task done improve-search --approval "Accepted 0007: search filters by tag and date."
```

`advance --to approval` walks through verify and review in one call, checking every gate. If a gate fails, it writes nothing. It does not walk out of draft.

Failures return to `fix`, then verify. Only failed verification counts toward `max_attempts`; review revisions do not. A real obstacle can block a task. Waiting for acceptance, a merge, or deployment is not an obstacle. Closing archives the task and writes a CHANGELOG entry from `## Summary`; it does not commit or merge anything.

## Task commands

- `task list` shows open tasks in queue order; `task show <id>` shows scope, progress, history, and the next step.
- `task advance <id> [--to <target>]` moves to the next stage or an explicitly selected legal target.
- `task scope <id> add <path>... --reason "..."` adds paths; `task scope <id> rm <path> [--reason "..."]` removes one.
- `task set <id> <field> <value>` sets `source`, `grade`, `depends`, or configured extra fields. Dependencies are comma-separated IDs; an empty value clears a field.
- `task block <id> --reason "..."` records an obstacle; the human decides where work resumes.
- `task drop <ids...> --reason "..."` closes tasks that won't be done (superseded, duplicate) from any open status: status `dropped`, moved to `specs/tasks/done/`, no CHANGELOG entry.
- `task done <ids...> --approval "..." --dry-run` previews batch closure. Every task must pass before any closes.
- `task index` regenerates `specs/tasks/_index.md`.

## Check and format

`specdev check` validates task contracts, state/log consistency, dependencies, scope, the task index, formatting, size limits, and spec health. Errors exit 1; warnings do not. It also reports stale local skills (`skill-stale`); `specdev skill update` fixes them. `--verbose` expands size warnings for unchanged files.

`specdev check --staged` is intended for pre-commit hooks. Scope findings are warnings there. In the working tree, scope findings are warnings by default; `[task] explicit_only = false` makes them errors and requires explicit task tracking for changes.

`specdev fmt [<file>...]` formats specs, open task files, and open tracks: soft-wrapped paragraphs, consistent bullets, and spacing around headings. Code, links, tables, and remark lines remain intact. Explicit paths must be within the supported spec set. Add `--check` to report formatting differences without writing.

## Inspect

- `specdev status` reports spec health, remarks, context plan progress, open tracks, and whether the server is up.
- `specdev scan` finds human remarks and adjacent agent answers in specs, open task files, and open tracks.
- `specdev list [--stats]` lists spec files; `--stats` adds Markdown metrics.
- `specdev stats [paths...]` reports Rust code stats from the server; see [server commands](#server-commands).

The global `--format json|toon` flag provides structured output for `check`, `task`, `track`, `fmt`, `scan`, `status`, `list`, `stats`, `service`, `decide`, `msg`, and `ws`. `init`, `skill`, and `tui` support text output only.

## Call log

Every `specdev` call and every `specdev-server` request is appended as one JSON line to `~/.specdev/logs/calls-YYYY-MM.jsonl` (UTC month; `SPECDEV_HOME` moves it), for later analysis of how agents use specdev. CLI lines (`"source": "cli"`) hold the time, duration in ms, session, working directory, version, the full arguments including prose (`--reason`, `--note`, `--approval`), the `decide` request, the exit code, and the error or refusal text. Server lines (`"source": "server"`) hold method, path, status, duration, session, project root, the request body, and the error message of failed requests. Stdout is not recorded.

- **Session:** `SPECDEV_SESSION` when set; otherwise the project directory. The CLI passes it to the server in the `specdev-session` header, so both sides of a call share it. Set `SPECDEV_SESSION` per agent session to tell sessions apart.
- **Privacy:** the log keeps full arguments and request bodies. The directory is 0700 and the files 0600; nothing leaves the machine.
- **Off:** `SPECDEV_CALL_LOG=0` (CLI and server) or `[log] calls = false` in `specdev.toml` (CLI, per project). A failed write never changes a command's output or exit code.
- No rotation and no analysis command yet; the files are plain JSON lines.

## Working with an agent

Start from `specs/overview.md` and `specs/ctx.md`. Use context for the current focus, shared constraints, task links, and the next action; keep detailed task plans in their task files. Ideas are possibilities; roadmap entries are work you've decided to pursue.

Human remarks in specs use the marker described in the [agent skill](../skills/specdev/SKILL.md#marker-protocol); agent answers stay beside them until the human requests compression. The skill supplies the full editing and acceptance rules.

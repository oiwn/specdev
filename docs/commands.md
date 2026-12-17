# CLI commands and task workflow

Run commands from your project root. Use `specdev --help` or `specdev task <command> --help` for all arguments. Task IDs accept the full ID, a number (`7`), or a slug.

## Setup

```sh
specdev init
specdev skill install --local
specdev skill check

# after upgrading the CLI: refresh the installed skills
specdev skill update
```

`init` creates missing spec files, `specdev.toml`, and root `CHANGELOG.md` and `AGENTS.md`. Existing files are preserved; the managed specdev section in `AGENTS.md` is added only once. Re-run `init` to restore missing scaffold files.

When the directory is a git root that `specdev-server` doesn't trust yet, `init` asks `Trust <root> for specdev-server? [y/N]`; y records it in `~/.specdev/trusted.toml` (created on first use; `SPECDEV_HOME` moves it), n writes nothing. `init -y` trusts without asking. Without a terminal and without `-y`, `init` prints a hint instead of asking, and an already trusted project is not asked again. See [Project identity](server.md#project-identity).

The project's name in the store is its folder name. After renaming the folder, run `specdev project rename <old-name>` in it; it asks before moving the tasks and mail to the new name (see [Moving or renaming a project](server.md#moving-or-renaming-a-project)).

Omit `--local` to install skills globally. `skill install` installs the bundled skills (the main skill plus `decide`, `code-health`, `orchestrator`, `crew`, and `workspace`) and reports each as installed, updated, or unchanged, with its version.

Inside a git repository, `skill install --local` and `skill update` also keep the installed skills visible to git when `.agents/.gitignore` ignores them (a plugin manager can leave a bare `*` there). They add exceptions for the bundled skills in a `# BEGIN specdev` to `# END specdev` block that specdev owns and rewrites in place; every other line of the file stays as it is, and the report says so in one line. Nothing happens when the file is missing, already lets the skills through, or when a root `.gitignore` ignores `.agents/` as a whole, which can't be undone from inside.

After upgrading the CLI, run `specdev skill update` instead of reinstalling by hand. It brings the bundled skills to the installed CLI's version in each scope where any of them is installed (global, local, or both), reports each skill as `skill install` does, and answers `not installed, skipped` for the other scopes. It writes only the bundled skills: other skills in the same folders, and other files in a bundled skill's folder, are left alone. `skill check` reports each installed skill as up to date, needs update (missing, stale, or modified files), or not installed, and prints the command that fixes it. The main skill follows the Agent Skills format and includes examples and a configuration reference.

To install the CLI from a checkout, run `cargo install --path .`. Default workspace builds select the CLI; its spec workflow needs neither the server nor an API key. Service commands are always built and need a running `specdev-server` only when invoked. `--no-default-features` disables the herdr workspace, not the service commands.

## Server commands

These talk to `specdev-server` over its user-only Unix socket (see [server setup](server.md)). `service start` and `service restart` run it in the background; the other commands need it running and otherwise exit 1 with the command that starts it. Each call sends the current directory, so the server knows the project.

```sh
# run specdev-server in the background
specdev service start
# server version, decider, queue, this project, cache
specdev service status
# server + remote store; non-zero if either is unavailable
specdev service health

# per-function Rust complexity, nesting, and length
specdev stats src
# advisory hosted-Jev answers for a JSON request
specdev decide --format toon < q.json
# threads with messages you haven't seen (see Mailbox)
specdev msg inbox --as orch --wait 60
# rebuild the store's event table from the call log
specdev events reindex

# after installing a new specdev-server: the running one keeps the old build
specdev service restart
# shut the server down
specdev service stop
```

`service health` prints one line for the server and one for the store. The store line says `connected` with the SurrealDB version and round-trip time, `unconfigured` when there is no store (`SPECDEV_DB_PATH=off`, or a `--no-default-features` server without `SURREALDB_*` settings), or `error` with the failure. It exits non-zero unless both are connected; with no server it prints one line naming `specdev service start`. `--format json` returns the same component states, including when the server is absent.

Installing a new `specdev-server` replaces the binary on disk, but a server that is already running keeps the code it started with, and the version number doesn't show it. When that has happened, `service status` and `service health` end with one line, `specdev-server was reinstalled after it started; run specdev service restart`; it is a warning and does not change the exit status of `service health`. `--format json` carries it as a `stale` field (`true`) on the status document and on the health report's `server` object, and leaves it out otherwise. `service restart` stops the running server and starts the new binary, waiting until it answers; with no server running it just starts one and says so. Like `stop`, it interrupts every project and agent that shares the server.

`stats` takes files or directories inside the project, relative to the current directory (default: the current directory). The server parses and caches the metrics per file; the CLI flags hotspots against `[stats.rust]` in `specdev.toml` and prints them as `name:line`. Hotspots are inspection candidates, not automatic refactoring decisions; they and parse errors never fail the command. The project must be trusted (`specdev init`).

`decide` reads `{"state": "...", "questions": {...}}` on stdin (boolean, choice, or score questions) and prints probabilities, the top answer, and confidence per question. The server sends them to hosted Jev; its key comes from `.env` in the directory where `specdev service start` ran or from `~/.specdev/.env`, so without one the server answers `decider_unconfigured`. A full queue is a "busy; retry later" error. Decisions are experimental and advisory only: they never approve or change tasks, and we are still finding where they fit into the workflow.

### Mailbox

`specdev msg` is how agents talk to each other through the task store; threads are the mailboxes (see [mailbox](server.md#mailbox)). Every command calls as a named agent: `--as <name>`, or `SPECDEV_AGENT` when the flag is not given. `orch` is the orchestrator: it reads and writes every thread and is the only one who closes them. Any other name sees only the threads it is in.

```sh
specdev msg send --as worker-1 --to orch --subject "5B stuck" \
  --kind question --body "the api type lacks X"
echo "answer" | specdev msg reply --as orch m7ubnt --kind answer
specdev msg show --as worker-1 m7ubnt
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

### Issues (tasks in the store)

`specdev issue` works on tasks stored in the task store (see [tasks](server.md#tasks)), next to the Markdown tasks of `specdev task`, which keep working unchanged. A task has a 4-character id such as `k7f3`. The caller is `--as <name>`, else `SPECDEV_AGENT`, else `operator`.

```sh
specdev issue new "Fix the TUI padding" --kind bug --priority p1 \
  --label tui --plan "- [ ] pad remarks"
specdev issue list --status in-progress --label tui
specdev issue show k7f3 [--field plan]...
specdev issue set k7f3 --version 2 --assignee worker-1 \
  --summary "padded all remark kinds"
specdev issue move k7f3 in-progress/implement --version 3
echo "done; tests pass" | specdev issue comment k7f3 --kind report
specdev issue link k7f3 blocks m2q9 --version 4 [--remove]
specdev issue log k7f3
specdev issue brief k7f3 [--last 5]
```

- `new` takes `--kind` (bug, feature, chore, research, maintenance), `--priority` (p0 to p3, default p2), `--risk` (safe, needs-approval, destructive), repeated `--label` and `--scope`, `--parent`, `--source`, and the text fields `--goal`, `--plan`, `--acceptance`. A task starts as `draft` at version 1.
- `set`, `move` and `link` name the version they read. A stale version is refused with one line, `k7f3: stale version 3, current is 5; re-read with issue show`, and a non-zero exit. `set` changes only the fields given; a repeated `--label` or `--scope` replaces the whole list.
- `move` goes to any status (`draft`, `ready`, `in-progress`, `approval`, `done`, `blocked`, `dropped`); a stage (`implement`, `verify`, `review`, `fix`) only with `in-progress`.
- `comment` appends to the task's timeline without a version: `--kind` comment (default), report, review, or remark; the body comes from `--body` or stdin, at most 4,000 characters.
- `log` prints the timeline, one line per event (what a `set` or `move` changed included). `brief` prints what a worker needs: the header, goal, plan, acceptance, scope, links, and the last comments.
- Text values may start with `-` (a Markdown checklist). Output is one line per item and one line on success; `--format json|toon` prints the server's records.

## Tracks

A track is a continuous task: ongoing work in one area kept in one plain Markdown file, `specs/tracks/<slug>.md`, that the agent rewrites in place. It has no frontmatter, stages, or scope. The agent works the first unit under `## Units`, runs the shared `## Acceptance`, updates the file, records a checkpoint, and stops for your check and commit. A track is open while its file is in `specs/tracks/`; close one by moving or deleting the file.

```sh
# scaffold the file
specdev track new socket-service
# open tracks, current unit, last checkpoint
specdev track list
# goal, progress, recent checkpoints, next step
specdev track show socket-service
# dated line + CHANGELOG entry
specdev track checkpoint socket-service "socket bound"
```

`track checkpoint` is the only command that writes a track, and only its `## Checkpoints` section; it has no gates. `check`, `fmt`, `scan`, and `status` cover open tracks. Use tasks for a single change that needs its own approval; a task can run alongside a track.

## TUI

```sh
specdev tui
```

The interactive viewer browses the specs, tasks, and tracks in the project and adds one-line `^^^` remarks on the selected block. It needs a terminal and writes only remarks, plus watches the project's mail read-only; task state still goes through commands.

- `Tab` (or Shift-Tab) switches the whole TUI between the work screen and the mail screen; popups and the composer keep Tab. Each screen keeps its own cursor and scroll, and the status bar shows `work · Tab: mail` or `mail · Tab: work`. On the work screen `↑`/`↓` or `j`/`k` move, `PgUp`/`PgDn` page, and `→`/`←` move between the files pane and the view. `b` hides or shows the files pane; hiding it moves the focus to the view, which takes the full width.
- The mail screen lists every thread newest first as `<subject> · <participants> · <n>` with closed threads under a folded `closed` row, and shows the selected thread's messages on the right (`from → to · kind · time`, then the Markdown body). It polls every few seconds and shows a status-bar notice for a new report or question; reading marks nothing seen and there is no reply or close. `↑`/`↓` move, `→`/`←` move between the thread list and the thread, and `stale` shows when the store is down.
- `→`/`l` step from files into the view and then into a list of items; `←`/`h` step back out. `[` and `]` change the group of files; `r`, `s`, and `t` jump to tracks, specs, and tasks. The files pane has a fixed width; long rows end in `…`.
- `Ctrl+P` opens the command palette: type to search, `↑`/`↓` to choose, `Enter` to run, and `Esc` to close. It holds "Switch theme" and "Statistics"; the statistics box scrolls with `↑`/`↓`, `j`/`k`, and `PgUp`/`PgDn`, and closes with `Esc` or `q`.
- `Enter` or `g` focuses the view from the files pane and opens the comment box from the view. `c` comments (reopening an open remark), `e` edits a remark, and `d` folds done items in the files pane or deletes a remark in the view.
- `Esc` keeps a draft or steps back; `q` quits after `y`/`n`, and `Ctrl-C` quits at once.

`[tui]` in `specdev.toml` sets `confirm_delete` and `confirm_quit`, the fixed files pane width `files_width` (default 32), the view's source-line `gutter` (default on, hidden when the view is narrower than 60 columns), and the `[tui.palette]` colors, which override the chosen theme; the theme itself is saved per user in `~/.specdev/tui.toml`. See [configuration](configuration.md#tui-viewer).

## Crews and workspaces

`.ws.ron` at the project root describes a herdr workspace: tabs, split layouts, the commands each pane runs, and the agents of a crew. `specdev` starts and closes it, and the `orchestrator`, `crew`, and `workspace` skills teach the agents their parts.

```sh
# build the workspace from .ws.ron and attach
specdev ws up
# compare .ws.ron with what the herdr session holds
specdev ws status
# stop the crew, close the workspace, and quit herdr when it holds nothing else
specdev ws down
```

`ws up` starts the herdr session if it is stopped and attaches; when the workspace already exists with its agents live, it only attaches. A herdr-restored layout (every `.ws.ron` agent gone, every pane an idle shell) is closed and built fresh; a workspace with any live agent or busy pane is never closed by `ws up`.

`ws down` stops each running crew agent gracefully: SIGTERM to its foreground process, up to five seconds for its name to leave `agent list`, then SIGKILL what is left, one line per agent. It closes the workspace, and when the session holds only this project's workspace it stops and deletes the session, so herdr quits and restores nothing. A session holding other workspaces keeps running, and `ws down` says so. The summary is printed before the close or stop request, so it is visible even when `ws down` runs inside the session; in that case the stop ends `ws down` before the delete, the session is left stopped, and the next `ws up` rebuilds the restored layout. `ws status` shows the workspace in `.ws.ron` next to what herdr holds.

- The **workspace** skill covers `.ws.ron`: the session, tabs, layouts, commands, and crew.
- The **orchestrator** skill covers driving workers: splitting work into graded packages, handing each over as a full brief in a herdr prompt, keeping parallel packages in different crates, collecting done and stuck reports from the mailbox (`specdev msg`), and reviewing and accepting the result.
- The **crew** skill covers a worker's side: generic names (`worker-1`, `worker-2`) with the role given by each prompt (implementer, live checker, researcher), staying in scope, and reporting done or stuck to `orch` with `specdev msg send`.

It requires the `herdr` cargo feature (on by default) and herdr itself. The core CLI remains agent-agnostic; only `ws` assumes herdr.

## Task workflow

The happy path is `draft -> ready -> implement -> verify -> review -> approval -> done`.

1. Create a draft with `specdev task new <slug>`. Declare scope, write the plan and acceptance checks, and review it with the human.
2. The human approves the draft: `a` on it in `specdev tui`, or a yes in chat, after which the agent runs `specdev task approve <id>`. Then advance to ready. Open human remarks prevent this transition. Approval is a state; the task body is the record of what was approved.
3. Advance again to implement. Several tasks may be in progress at once, up to `[pipeline] max_in_progress` (0 = unlimited, the default); tasks awaiting final approval do not count. The start makes the caller the task's owner when it has none, and is refused when the task's files overlap an in-progress task's unless `--overlap "<reason>"` is given.
4. Implement within scope and tick completed Plan items. Add newly needed paths with `task scope` before editing them.
5. Run the Acceptance commands and tick only checks that passed. The agent runs commands; specdev checks the recorded results.
6. Review the diff and write `## Review`. Show the result to the human and ask them to accept it.
7. Resolve any required Manual checks with evidence, then, once the human accepts, close the task with `specdev task done <id>`.

State commands own frontmatter and `## Log`; task prose is preserved. They refuse changes that would introduce task validation errors. Files already changed when implementation begins form a scope baseline; editing them again makes them subject to scope checks.

```sh
specdev task new improve-search
specdev task scope improve-search add src/search.rs \
  --reason "Implement search changes"

# After writing and reviewing the draft
# (or the human presses A in specdev tui)
specdev task approve improve-search
specdev task advance improve-search
specdev task advance improve-search

# After implementing, verifying, and writing the review
specdev task advance improve-search --to approval

# After the human accepts the result
# and manual checks are resolved
specdev task done improve-search
```

`advance --to approval` walks through verify and review in one call, checking every gate. If a gate fails, it writes nothing. It does not walk out of draft.

Failures return to `fix`, then verify. Only failed verification counts toward `max_attempts`; review revisions do not. A real obstacle can block a task. Waiting for acceptance, a merge, or deployment is not an obstacle. Closing archives the task and writes a CHANGELOG entry from `## Summary`; it does not commit or merge anything.

### Parallel tasks

A crew can work on several tasks at once in one working tree. specdev keeps them apart by their files and records who owns each task; it does not create branches or worktrees.

- **Limit.** At most `[pipeline] max_in_progress` tasks may be in progress (0 = unlimited, the default; 1 is one at a time). A start past the limit is refused with the count and the setting: `2 tasks in progress; [pipeline] max_in_progress is 2 (0 = unlimited)`. Tasks in approval don't count.
- **Owner.** A start (ready → in-progress) makes the caller (`--as <name>`, else `SPECDEV_AGENT`, else `operator`) the task's owner when it has none, and never replaces an owner. `task show` and `task list` show the owner; hand a task over with `specdev task set <id> --assignee <name> --version <n>`.
- **Files.** The CLI resolves each task's scope to the files of the repository (tracked and untracked ones an entry covers; an entry that matches nothing, such as a file still to be created, is kept as a path) and stores that set before anything reads it: at `task new --scope`, `task scope add|rm`, the start, `task conflicts`, and `task next`. A sync that fails prints a warning and the stored set is used until the next of these points.
- **Overlap.** A start whose files overlap an in-progress task's is refused, naming the tasks and the shared paths. `specdev task advance <id> --overlap "<reason>"` lets it start and records the reason on both tasks; use it only when the edits truly don't meet. The limit is checked first, so a reason is no way past a full `max_in_progress`.
- **Planning.** `specdev task next` groups the ready tasks: `can start together: …` (no shared file between them, in priority order), `after them: <id> (shares <path> with <id>)` or `(max_in_progress is <n>)`, `<id> waits for <ids>` (its `depends` links point at tasks that aren't done), and `<id> shares <path> with <id> (in progress)`. `specdev task conflicts [<id>]` lists the pairs of open tasks that plan to change the same file, or `no conflicts`. Both are advice: a `depends` link or a conflict between two ready tasks never refuses a start.

```sh
# which ready tasks can start together
specdev task next
# pairs of open tasks that plan to change the same file
specdev task conflicts
specdev task conflicts k7f3
# start a task in a worker's name, past an overlap, with the reason recorded
specdev task advance m2q9 --as worker-2 --overlap "reads the config only"
```

## Task commands

- `task list` shows open tasks in queue order; `task show <id>` shows scope, progress, history, and the next step.
- `task advance <id> [--to <target>] [--overlap "<reason>"]` moves to the next stage or an explicitly selected legal target; `--overlap` lets a start go ahead although the task's files overlap an in-progress task's and records the reason on both tasks (see [Parallel tasks](#parallel-tasks)).
- `task next` lists the ready tasks that can start together, and why the others wait.
- `task conflicts [<id>]` lists the pairs of open tasks that plan to change the same file.
- `task scope <id> add <path>... --reason "..."` adds paths; `task scope <id> rm <path> [--reason "..."]` removes one.
- `task set <id> <field> <value>` sets `source`, `grade`, `depends`, or configured extra fields. Dependencies are comma-separated IDs; an empty value clears a field.
- `task block <id> --reason "..."` records an obstacle; the human decides where work resumes.
- `task drop <ids...> --reason "..."` closes tasks that won't be done (superseded, duplicate) from any open status: status `dropped`, moved to `specs/tasks/done/`, no CHANGELOG entry.
- `task done <ids...> --dry-run` previews batch closure. Every task must pass before any closes.
- `task index` regenerates `specs/tasks/_index.md`.

## Check and format

`specdev check` validates task contracts, state/log consistency, dependencies, scope, the task index, formatting, size limits, and spec health. Errors exit 1; warnings do not. It also reports stale local skills (`skill-stale`); `specdev skill update` fixes them. `--verbose` expands size warnings for unchanged files.

`specdev check --staged` is intended for pre-commit hooks. Scope findings are warnings there. In the working tree, scope findings are warnings by default; `[task] explicit_only = false` makes them errors and requires explicit task tracking for changes.

With the server up, the scope check compares the changed files with the scope and baseline of every task in progress (every task in approval when none is). A path any of them covers is fine; one that none covers is reported against all of them, naming any other open task whose scope has it. `specdev check --task <id>` guards with that one task's scope and baseline alone, whatever its status, which is what a worker on one of several parallel tasks needs.

`specdev fmt [<file>...]` formats specs, open task files, and open tracks: soft-wrapped paragraphs, consistent bullets, and spacing around headings. Code, links, tables, and remark lines remain intact. Explicit paths must be within the supported spec set. Add `--check` to report formatting differences without writing.

## Inspect

- `specdev status` reports spec health, remarks, context plan progress, open tracks, and whether the server is up.
- `specdev scan` finds human remarks and adjacent agent answers in specs, open task files, and open tracks.
- `specdev list [--stats]` lists spec files; `--stats` adds Markdown metrics.
- `specdev stats [paths...]` reports Rust code stats from the server; see [server commands](#server-commands).

The global `--format json|toon` flag provides structured output for `check`, `task`, `track`, `fmt`, `scan`, `status`, `list`, `stats`, `service`, `decide`, `msg`, `issue`, and `ws`. `init`, `skill`, and `tui` support text output only.

## Call log

Every `specdev` call, every `specdev-server` request and every mail write is appended as one event to `~/.specdev/logs/calls-YYYY-MM.jsonl` (UTC month; `SPECDEV_HOME` moves it), for later analysis of how agents use specdev. Each line is the same envelope:

- `id` (time-ordered), `at` (RFC 3339 UTC), `v` (envelope version, now 1), `source` (`cli` or `server`), `kind` (`cli.call`, `server.request`, `mail.post`, …);
- `actor` (the `--as` name, else `SPECDEV_AGENT`, else `operator`), `session`, `project` (`id` and `name`);
- `request` (shared by a CLI call and the server request it made), `outcome` (`ok`, `refused` or `error`), `error_code`, `ms`, a one-line `summary`;
- `data`, shaped per kind. `cli.call` holds the arguments, exit code, version and working directory; `server.request` holds method, path, status and body size; `mail.*` holds ids, kind, lengths and recipients.

Lines from before the envelope (no `v`) stay in the files and are skipped by the event table. Stdout is not recorded.

- **Session:** `SPECDEV_SESSION` when set; otherwise the project directory. The CLI passes it to the server in the `specdev-session` header. Set `SPECDEV_SESSION` per agent session to tell sessions apart.
- **Privacy:** message bodies (`--body`) and `decide` input are logged as their length only; other prose arguments (such as `--reason`) are kept in full. The directory is 0700 and the files 0600.
- **In the store:** specdev-server copies new events into the `event` table in the background; `specdev events reindex` rebuilds that table from the files ([server](server.md#events)).
- **Off:** `SPECDEV_CALL_LOG=0` (CLI and server) or `[log] calls = false` in `specdev.toml` (CLI, per project). A failed write never changes a command's output or exit code.
- No rotation and no analysis command yet; the files are plain JSON lines.

## Working with an agent

Start from `specs/overview.md` and `specs/ctx.md`. Use context for the current focus, shared constraints, task links, and the next action; keep detailed task plans in their task files. Ideas are possibilities; roadmap entries are work you've decided to pursue.

Human remarks in specs use the marker described in the [agent skill](../skills/specdev/SKILL.md#marker-protocol); agent answers stay beside them until the human requests compression. The skill supplies the full editing and acceptance rules.

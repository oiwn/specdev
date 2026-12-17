# Tasks — the current workflow

How stored tasks work today (2026-12-17), as built, before the planned rework of the whole concept. This spec describes; it doesn't decide. Where the code and older specs disagree, this file follows the code and lists the gap under "Known gaps".

## What a task is

- A task is the core unit of work. It lives in the database behind specdev-server, not in the repo. Agents and the operator change it only through the CLI (`specdev task …`) and the TUI.
- Specs and tracks stay in the repo. A task can name where it came from (`--source`, for example a track unit), but nothing ties a task's state to a track.
- Every task has:
  - a short random id (`mtbv`) and a readable slug (`tui-mail-caller`), and either one works in commands;
  - a title, kind, priority (`p0`–`p3`), risk and labels;
  - a scope (the paths it may change), an owner (`assignee`), links to other tasks, and the created and updated times;
  - a version number that every change bumps;
  - a Markdown body;
  - a timeline of events (transitions, edits, comments, ticks).
- Writes are optimistic: `task set`, `task edit` and `task link` need `--version <N>` and are refused when someone changed the task since it was read.
- Every command takes `--as <name>`, and the name goes on the timeline. The default is `SPECDEV_AGENT`, or `operator`.

## The body

- Required sections: `## Plan` and `## Acceptance`, both checkbox lists.
- Optional sections: `## Summary`, `## Manual checks`, `## Context`, `## Findings`, `## Review`, `## Spec updates`. The list is in `specdev.toml` (`[task] required_sections`, `optional_sections`). A body with any other `##` section is refused.
- The section jobs:
  - **Plan:** the steps to build;
  - **Acceptance:** the commands and facts checked at verify;
  - **Manual checks:** what the operator checks by hand before done;
  - **Summary:** one line, which becomes the CHANGELOG entry;
  - **Review:** written by the reviewer before approval.
- `task edit` replaces exact text in the body; `task tick <id> <section> <n>` ticks the nth checkbox of a section.
- Remarks: the operator writes `^^^` lines in the body; the agent answers with `&&&` and edits. An open `^^^` counts as an open remark.

## Statuses and stages

The statuses are fixed:
- `draft`
- `ready`
- `in-progress`, with one of the stages `implement`, `verify`, `review` or `fix`
- `approval`
- `done`
- `blocked`
- `dropped`

A draft also carries an `approved` mark.

The legal moves (`specdev_api::pipeline::is_legal`):
- draft → ready, and ready → draft (which clears the approval);
- ready → implement;
- implement → verify;
- verify → review, or verify → fix;
- review → fix, or review → approval;
- fix → verify;
- approval → fix, or approval → done;
- blocked → draft, ready, or any stage;
- blocking (`task block`) works from any open status, and dropping (`task drop --reason`) from any open status; done and dropped are final.

`task advance <id>` takes the happy-path next step (draft → ready → implement → verify → review → approval, and fix → verify). `--to <status or stage>` picks another legal move. From approval or blocked, `--to` is required.

## Gates

`src/gate.rs` checks the body; the server checks the move is legal and the limits.
- **draft → ready:** the draft must be approved (`approved` mark), and no `^^^` may be open.
- **implement → verify:** every Plan box is ticked.
- **verify → review:** every Acceptance box is ticked.
- **review → approval:** `## Review` has text.
- **approval → done** (`task done`): every Manual checks box is ticked, and a Summary exists for the CHANGELOG.
- **Entering fix** more than `[pipeline] max_attempts` times (3 here) blocks the task instead.
- **Starting a task** (ready → implement):
  - it is refused past `[pipeline] max_in_progress` (0 means no limit);
  - it is refused when the task's files overlap a task in progress, unless the start passes `--overlap "<reason>"`, which is logged on both tasks;
  - the start makes the `--as` name the owner.

## The two approvals

Both are called "approval", which confuses; they're different steps.
1. **Approve the plan.** The operator reads the draft, settles every remark, and presses `a` in the TUI (or tells an agent, which runs `specdev task approve <id>`). Only then can a draft move to ready. Editing the body after approval doesn't clear the mark; only going back to draft does.
2. **Accept the result.** The task reaches the `approval` status after review. The operator runs the Manual checks and says yes; the agent ticks them and runs `task done`. If something is wrong, the task goes back to fix (`task advance <id> --to fix`).

## Who moves a task

- **Operator:** writes or asks for tasks, leaves remarks, approves plans (`a`), runs Manual checks, accepts results, deletes closed tasks (`d` in the TUI).
- **Orchestrator** (in a crew):
  - drafts tasks and folds remarks;
  - starts a task in the worker's name (`task advance <id> --as worker-1`) and sends the brief;
  - after the worker reports, reviews the diff, runs the full checks, ticks the boxes, writes `## Review`, and advances to approval;
  - runs `task done` once the operator accepts.
- **Worker:** builds what the brief says and reports through the mailbox. It doesn't change the task's state.
- **Solo agent:** does the orchestrator's and the worker's parts itself.
- **Small work skips tasks:** a clear small change is a direct edit with no task and no approval.

## A task's life, step by step

1. An agent creates a draft with `specdev task new --slug … --kind … --body-file …`. It shows `?` in the TUI.
2. The operator reads it and leaves `^^^` remarks; the agent answers and edits, until none are open.
3. The operator approves with `a`. The row turns `◉`.
4. The orchestrator moves it to ready, then starts it for a worker: implement (`∆`). The worker builds it and reports.
5. The orchestrator ticks Plan → verify (`⊤`), runs the checks and ticks Acceptance → review (`◊`), then writes `## Review` → approval (`!`). A failure loops through fix (`↩`).
6. The operator runs the Manual checks and accepts; the orchestrator runs `task done` (`✓`), which writes the Summary into `CHANGELOG.md`.
7. Later the operator can delete the closed task with `d`. Deleting is TUI-only by decision (2026-12-17): the CLI has no `task delete`.

The status icons and the legend (`L` in the TUI) are in `specs/tui.md`.

## Parallel tasks

- Several tasks can be in progress at once (`max_in_progress`, 0 = no limit).
- Each task has a list of files it plans to touch (the file graph, `src/task/files.rs`). It's built from the scope and synced to the server.
- `specdev task conflicts` lists pairs of open tasks that share a file. `specdev task next` suggests the ready tasks that can start together, and says why the others wait.
- `specdev check --task <id>` checks one task.
- **Starting claims the task:** the start sets `assignee` to the actor when the task has no owner. Other actors aren't refused; the timeline records who acted.
- **Overlap is refused on a start:** a start whose files overlap a task in progress is refused, unless `--overlap "<reason>"` is given. The reason is logged on both tasks.
- **The graph is a planning aid,** synced before every decision (start, `conflicts`, `next`). `check` stays the guard against what actually changed. `depends` links only shape the suggestions. Export leaves the graph out; the next sync rebuilds it.
- **Rejected** (operator 2026-12-14):
  - git worktrees, because each needs its own Rust build;
  - an awaiting-deployment state;
  - refusing state commands from non-owners.

## Scope

- `scope` is the list of paths (globs) a task may change. It is written with the Plan in the draft and approved with it.
- A path without glob characters covers everything under it. Anything under `specs/` and the project's `[scope] always_allowed` globs (such as `Cargo.lock`) never count against it.
- **Expansion is declared, never silent:** `specdev task scope <id> add <path> --reason "…"` logs the reason. A large expansion means the plan was wrong.
- **The start records a baseline:** the files already dirty at the start, so they aren't counted against the task.
- **`specdev check` compares** the changed files (from the `git` CLI, read-only) with the scope of the tasks in progress, minus their baselines. Without git the check is skipped with a warning.

## State and prose

- **Structured state goes through commands:** status, stage, approval, scope, owner, links, history. Each write is versioned in the store (`specs/protocols/store.md`).
- **Prose is the agent's:** the body sections, edited with `task edit` and ticked with `task tick`. Commands never rewrite prose they don't own.
- Every state command leaves a history entry, so who did what is on the task's timeline.

## ctx.md

- `specs/ctx.md` is the working context: the first file an agent reads after the overview. It holds the current focus, the tracks and tasks in play, open points that belong to no single task, an Inbox for new ideas, and Next.
- It doesn't hold task plans (tasks), durable architecture (the overview and the specs), or the task list (the store).
- specdev never writes it. `check` warns when it is over its word limit or names a task that isn't active.

## Known gaps

- The `## Review` gate has no reviewer identity. Any agent can write it, and the orchestrator does today.
- The two approvals share one word; the TUI header's "waits for" line is the only thing that tells them apart.
- An approved draft whose body is edited keeps its approval, so the operator approved an earlier text.
- Fix rounds have no place in the body: a fix round's items go into `## Plan`, because the section list is fixed.
- `task next` gives wrong advice when the file sync fails (`specs/tracks/bugs.md`, unit 1).
- Mail and tasks aren't linked: a worker's report names the task only in its subject.

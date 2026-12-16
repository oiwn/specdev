# Research: parallel tasks

Task kql5 `parallel-tasks`. Decided by the operator on 2026-12-14; this note keeps the inventory and the reasons short so the task body can stay a plan.

## Problem

In a downstream project a crew built two tasks at once. specdev refused to start the second, so it stayed `ready` while it was being built, `check` flagged its files as out of scope, and tasks were advanced in whatever order the single-slot rule allowed.

## Where the single-task rule lived

- Server: the advance transaction in `crates/server/src/task/surreal.rs` refused `in-progress` while another task of the project was in progress.
- `src/check.rs` `scope_check`: the owners are every in-progress task (or every approval task when none is in progress), but the `out-of-scope` message named only the first.
- `src/task/pipeline.rs`: ready → in-progress records a baseline of already-dirty files; with several tasks the other tasks' dirty files land in the baseline, which is correct.
- `ctx_task_refs` in `src/check.rs` already accepts any in-progress or approval task.
- The specdev skill said "one task in progress".

## Decisions

- The number of in-progress tasks is a setting, `[pipeline] max_in_progress`, 0 = unlimited, the default.
- Starting a task claims it for the actor through the existing `assignee` field, only when it has no owner. Other actors are not refused; the timeline records who acted.
- The store keeps a task → files graph (`file`, `touches`), derived in the CLI from the task's scope and `git ls-files`. A start whose files overlap an in-progress task is refused unless `--overlap "<reason>"` is given; the reason is logged on both tasks.
- The graph is a planning aid synced before every decision (start, `conflicts`, `next`); `check` stays the guard against the real changes.
- `task next` suggests ready tasks that can start together; `depends` links only shape the suggestion.
- Export/import skips the graph; the next sync rebuilds it.

## Rejected

- Git worktrees, now and later: every worktree needs its own Rust build. Parallel work shares one tree and the file graph keeps tasks apart.
- An awaiting-deployment state: approval holds no slot, and with no limit nothing waits on one. Post-release checks stay Manual checks.
- Refusing state commands from non-owners.

## Follow-up idea

- Record the files a task actually changed against its planned files, to measure how good scopes are (for `specs/ideas.md`, after the operator agrees).

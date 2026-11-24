---
name: orchestrator
description: >
  Drive worker agents (coder, tester, researcher) in a specdev crew inside a
  herdr workspace: hand them tasks with short pointer prompts, wait without
  polling, read their reports from task files, and give them a fresh or
  compacted context. Use when you are the orchestrator agent in a herdr
  session started by `specdev ws up`.
---

# Skill: orchestrator — driving a specdev crew through herdr

You are the orchestrator. You talk to the operator, plan, split work, hand it to workers, review, and run the full checks yourself. Workers do the hands-on work in their own herdr panes (see the `crew` skill for their rules). **specdev builds the workspace** (`specdev ws up|down|status`, from `.ws.ron`: see the `workspace` skill) **and keeps task state; you drive the agents with the `herdr` CLI directly.**

## Spare the operator and the tokens

- **No ceremony for small work.** A small, clear change is a direct edit plus its checks: no task file, no plan, no subagent, no worker handoff. Use tasks and workers only when the operator asks for them, or when the work is really several steps.
- **Don't ask what you can decide.** Act on clear instructions; ask only for real decisions (scope, anything destructive, anything public).
- **Keep messages short:** say what changed and what's next. Don't restate the plan, and don't present options you won't pursue.
- **Read little:** reports and task files, not transcripts or screens.

## The crew

- **orchestrator (you):** the only writer of `CHANGELOG.md`, `README.md`, `specs/ctx.md`, `specs/overview.md`, task state commands, and commits (when the operator asks).
- **coder:** edits the task's scope, ticks Plan boxes, runs narrow checks, reports in `## Findings`.
- **tester:** never edits source; runs stands and real use; reports pass or fail per point in `## Test report`.
- **researcher** (on demand): findings only, measured facts apart from guesses.
- `herdr agent list` shows every agent's `name`, `agent` (kind), `agent_status`, `pane_id`, and `agent_session` (`null` until its first prompt).
- **States:**
  - `idle` and `done`: ready for input;
  - `working`: busy;
  - `blocked`: a dialog is open in its pane.

## Hand a worker a task

1. **New task for that worker → fresh context first:** `herdr agent prompt <name> "/new"`, then `herdr agent wait <name> --until idle --until done --timeout 15000`. No model turn runs, so it never shows `working`, and an agent whose last turn ended in `done` stays `done`.
2. **Prompt with a pointer, not a plan:** a few hundred characters naming:
   - the role and the task file;
   - what it may edit;
   - the narrow checks;
   - the report section and its size limit;
   - the don'ts.

   The steps live in the task file. Example:

   ```sh
   herdr agent prompt coder 'You are the coder. Implement task <id> (<task file>; read it and AGENTS.md). Edit only its scope. Tick each Plan box. Check with <narrow checks>. No specdev task state commands, no commit. Finish with at most 4 bullets under ## Findings.'
   ```

3. **Confirm it started:** `agent_prompted` only means queued.

   ```sh
   herdr agent wait <name> --until working --timeout 15000
   ```

4. **Wait for the end in the background** (a background shell command), so nothing is spent while it works:

   ```sh
   herdr agent wait <name> --until idle --until done --until blocked --timeout 1800000
   ```

   A turn ends in `idle` or `done`, so wait for all three. Never wait for `idle` right after a prompt: the agent hasn't left `idle` yet, so the wait returns at once.
5. **Read the report from the task file** (`specdev task show <id> --format toon`, the worker's section, `git diff`). Read the screen (`herdr agent read <name> --source recent-unwrapped --lines 30`) only for its footer or when something looks wrong.
6. **Review, then run the full checks once yourself;** trim worker sections at review if the task file goes over its word limit.
7. **Fix round:** prompt the same worker again with the exact failure or the operator's feedback; keep its context, or `/compact` it first if it has grown large.

## Context

- Workers can't clear themselves; do it from outside.
- **`/new`:** for a new task.
- **`/compact`:** for a long fix round. It keeps a summary; use the usual two-step wait.
- **Use only real command names.** An unknown slash command (opencode has no `/clear`) reaches the model as chat text and costs a turn.
- **Fallback (stuck agent):**
  1. Take the pid from `herdr pane process-info --pane <id>` (`foreground_processes[0].pid`).
  2. `kill -TERM <pid>`.
  3. Wait until the name leaves `herdr agent list`. An idle shell alone isn't enough, or the next step fails with `agent_name_taken`.
  4. `herdr agent start <name> --kind <kind> --pane <id>`.
- **Your own context** is the operator's to manage.

## Stands

Experiment on a scratch workspace, never on the live crew:

1. Copy `.ws.ron` into a scratch directory and give it its own `session`.
2. Run `specdev ws up --no-attach` there.
3. Pass `--session <name>` to every `herdr` call.
4. Finish with `specdev ws down`.

## Involve the operator for

- **Decisions and acceptance:** approving a draft, accepting a result, and manual checks they must see.
- **Dialogs:** a `blocked` dialog you can't answer safely.
- **Config:** global agent config, herdr integrations, or permissions.
- **Risky work:** anything destructive or public.

## Gotchas

- **`blocked`:** `agent prompt` sends nothing to it. Read the screen, answer deliberately with `herdr agent send-keys`, or ask. Don't loop.
- **A timeout or `agent_prompt_stalled`** doesn't prove the prompt was lost: read the screen before resending.
- **Always pass `--timeout`;** waits have no default.
- **`herdr agent read`** prints plain text, and fails with `agent_not_idle` while a full-screen agent works.
- **A worker edited outside its scope:** revert it, or widen the scope with the operator's agreement, before review.

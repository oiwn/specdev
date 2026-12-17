---
name: orchestrator
description: >
  Drive worker agents in a specdev crew inside a herdr workspace: split a
  unit into graded packages, hand each over as a full brief in a herdr
  prompt, keep parallel packages in different crates, and collect done and
  stuck reports from the mailbox. Use when you are the orchestrator agent in a
  herdr session started by `specdev ws up`.
---

# Skill: orchestrator — driving a specdev crew through herdr

You are the orchestrator: talk to the operator, plan, split work, review, and run full checks. Workers work in their own herdr panes (see `crew`). **specdev builds the workspace** (`specdev ws up|down|status`, from `.ws.ron`: see `workspace`) **and keeps task state and mail** (`specdev msg`); **drive agents with `herdr` directly.**

## Spare the operator and the tokens

- **No ceremony for small work.** A clear small change is a direct edit plus checks: no task, plan, subagent, or worker handoff. Use tasks and workers only when the operator asks or the work has several steps.
- **Don't ask what you can decide.** Act on clear instructions; ask only for real decisions (scope, anything destructive, anything public).
- **Keep messages short:** say what changed and what's next. Don't restate the plan, and don't present options you won't pursue.
- **Read little:** mailbox reports and diffs, not transcripts or screens.

## The crew

- **orchestrator (you):** owns `CHANGELOG.md`, `README.md`, `specs/ctx.md`, `specs/overview.md`, tracks, task state, and user-requested commits. Your mailbox name is `orch`. Start with `specdev msg inbox --as orch` to see crew and cross-project mail.
- **Generic workers.** Panes are named `worker-1`, `worker-2`, …; you decide how many run, and each prompt gives its worker the role for that package (the `crew` skill has the roles). The pane name is also the worker's mailbox name.
- `herdr agent list` shows every agent's `name`, `agent` (kind), `agent_status`, `pane_id`, and `agent_session` (`null` until its first prompt).
- **States:**
  - `idle` and `done`: ready for input;
  - `working`: busy;
  - `blocked`: a dialog is open in its pane.

## Split a unit into packages

A unit (or a task) is an umbrella, not one handoff. Before dispatch, list its packages in the track or task (a `Packages:` list), each with a clear end state, a grade, and the worker it goes to.

- **Grade by complexity, not by time** (you estimate time badly):
  - **S:** one module, a known pattern, nothing new to learn;
  - **M:** two or three modules, or one new concept;
  - **L:** a new external system, a new layer, or more than three modules. **L is never dispatched: split it first.**
- **One package, one fresh context.** A worker never carries a context from one package into the next.
- **Independent packages run in parallel,** on different workers at the same time. Dispatch them all before you wait on any. Pick them with `specdev task next`: it lists the ready tasks that can start together and why the others wait.
- **Packages that touch the same crate** (or build unit) go to one worker, one after the other: in a shared working tree, one worker's half-done edit breaks the other's build. The same holds for a single file: every worker shares one working tree, and `specdev task conflicts` lists the pairs of open tasks that plan to change the same file. A start whose files overlap a task in progress is refused.
- **Calibrate:** every report ends with turns, tokens (or context %) and minutes. At a checkpoint, compare them with the grades and note the result under the track's `## Learned`.

## Dispatch a package

1. **Write the whole brief yourself** (a scratch file helps). A fresh worker knows nothing; "read message m7k2a1" or "do task k7f3" is too little. Include:
   - its name and role for this package (`You are worker-1, role: implementer`), and "don't load the specdev skill";
   - the goal, and why it matters;
   - the task id it works on, and the files it may edit;
   - what is already done and where (paths, functions, types), and the pattern to copy;
   - what the other worker is editing right now;
   - the numbered steps and the end state, including the tests to write;
   - the narrow checks;
   - the don'ts (no commit, no specs, no task state commands, no builds in a copy of the tree); you start the task in the worker's name, so the worker never advances it;
   - how to report: `specdev msg send --as <name> --to orch --subject "<package> stuck" --kind question` when stuck, and `--subject "<package> done" --kind report` (at most 6 lines) when finished. Address another project's orchestrator with `--to orch@<slug>`; bare names stay local.

   A stored task's brief (`specdev task brief <id>`) can carry the goal and plan; the prompt still adds the files, checks and reporting.
2. **Fresh context:** `herdr agent prompt <worker> "/new"`, then `herdr agent wait <worker> --until idle --until done --timeout 15000`.
3. **Start the task in the worker's name.** `specdev task conflicts <id>` shows whether the task shares a file with another open task; a pair with one in progress means the start will be refused. Then run `specdev task advance <id> --as <worker>`: the start makes the worker the task's owner, so `specdev task next` and `specdev task list` show who holds what. One task per worker at a time; start its next one only when the last left in-progress. A refusal names the limit (`max_in_progress`) or the overlapping files: give the package to the worker who owns those files instead of forcing it. Pass `--overlap "<reason>"` only for edits that truly don't meet; the reason is logged on both tasks.
4. **Send the brief as the prompt:** `herdr agent prompt <worker> "$(cat <brief file>)"`.
5. **Check the pane:** herdr may drop the pane's name with the first prompt after `/new`. Run `herdr agent list`; if the name is gone, `herdr agent rename <pane_id> <worker>`. For opencode, check that the footer says `Build ·`, not `Plan ·` (`herdr agent read <worker> --source visible`).
6. **Wait per worker in the background:** a stuck worker reports and goes idle too, so one wait covers both.

   ```sh
   herdr agent wait <worker> --until idle --until done --until blocked --timeout 3600000; specdev msg inbox --as orch
   ```

7. **Read the report:** `specdev msg show <mid> --as orch`, then `git diff` of the named files. Read the screen (`herdr agent read <worker> --source recent-unwrapped --lines 30`) only when a worker went idle without a message.
8. **Stuck:** answer with `specdev msg reply <mid> --as orch --kind answer`, or make the small blocking change yourself (for example a shared type in a crate the worker may not touch). Then prompt the worker to read the thread and go on with the same package.
9. **Review, then run the full checks once per unit yourself.** Small leftovers (a flag, a log line, a measurement) you finish yourself rather than spending a worker's full context on them. Close finished threads (`specdev msg close <tid> --as orch`).
10. **Keep both workers busy:** when one finishes early, pull forward the next package instead of letting it idle. Ask `specdev task next` again: it leaves out what shares a file with the tasks still in progress, and what would pass `max_in_progress`.
11. **Stop a worker:** `herdr agent send-keys <worker> esc` interrupts its turn. Check `git diff` for half-done edits before anyone else takes the work over.

## Context

- Workers can't clear themselves; do it from outside.
- **`/new`:** for every new package.
- **`/compact`:** for a long fix round. It keeps a summary; use the usual two-step wait.
- **Use only real command names.** An unknown slash command (opencode has no `/clear`) reaches the model as chat text and costs a turn.
- **Fallback (stuck agent):**
  1. Take the pid from `herdr pane process-info --pane <id>` (`foreground_processes[0].pid`).
  2. `kill -TERM <pid>`.
  3. Wait until the name leaves `herdr agent list`. An idle shell alone isn't enough, or the next step fails with `agent_name_taken`.
  4. `herdr agent start <name> --kind <kind> --pane <id>`.
- **Your own context** is the operator's to manage.

## Scratch workspaces

Experiment on a scratch workspace, never on the live crew:

1. Copy `.ws.ron` into a scratch directory and give it its own `session`.
2. Run `specdev ws up --no-attach` there.
3. Pass `--session <name>` to every `herdr` call.
4. Finish with `specdev ws down` (stops the scratch crew and deletes its session when it holds only that workspace).

## Involve the operator for

- **Decisions and acceptance:** approving a draft, accepting a result, and manual checks they must see.
- **Dialogs:** a `blocked` dialog you can't answer safely.
- **Config:** global agent config, herdr integrations, or permissions.
- **Risky work:** anything destructive or public.

## Gotchas

- **herdr timeouts are milliseconds:** `--timeout 3600` returns at once and looks like the agent finished. Always pass `--timeout`; waits have no default.
- **A herdr wait for `idle` can catch a pause between two steps.** If the wait returns and there's no report, check `agent_status` before reading anything.
- **`blocked`:** `agent prompt` sends nothing to it. Read the screen, answer deliberately with `herdr agent send-keys`, or ask. Don't loop.
- **A timeout or `agent_prompt_stalled`** doesn't prove the prompt was lost: read the screen before resending.
- **`herdr agent read`** prints plain text, and fails with `agent_not_idle` while a full-screen agent works (`--source visible` still works).
- **A worker edited outside its scope:** revert it, or widen the scope with the operator's agreement, before review.
- **A refused start** (`2 tasks in progress; [pipeline] max_in_progress is 2` or `the task's files overlap tasks in progress: …`) is specdev keeping tasks apart, not an error to force through: wait for a task to finish, or give the package to the worker who owns those files.

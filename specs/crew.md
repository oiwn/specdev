# Crew: an orchestrator and workers

How a specdev crew works today (2026-12-17): who does what, how work is handed over and reported, and how contexts are kept small. The recipes the agents follow are in the bundled skills `orchestrator`, `crew` and `workspace`. This spec says what they're meant to achieve. The workspace protocol (herdr, `.ws.ron`, `ws up` and `ws down`) is in `specs/protocols/herdr.md`; the task lifecycle is in `specs/tasks.md`.

## Decided

- **The operator talks to one agent, the orchestrator** (Claude Code). It plans, writes tasks, splits them into packages, briefs the workers, reviews, runs the full checks, and commits when asked.
- **Workers are generic slots** (`worker-1`, `worker-2`, …, opencode on a cheap model). The orchestrator gives each prompt a role: implementer, tester or researcher. The project fixes how many slots run, not what each one does.
- **Only the orchestrator knows specdev.** It loads the specdev skill and moves task state. A worker follows its prompt and the `crew` skill. It never loads the specdev skill and never advances a task.
- **specdev builds the workspace; herdr runs the agents.** `specdev ws up` starts the crew from `.ws.ron`. After that, the orchestrator calls `herdr` directly to prompt, wait, read and reset. specdev has no agent commands and never will (AGENTS.md).
- **No worktrees.** Everyone shares one checkout. Parallel tasks are kept apart by the file graph (`specs/tasks.md`, Parallel tasks).
- **Nothing polls.** Agents sleep on herdr waits, and mail is read after waking.
- **The orchestrator's own context** is the operator's to manage.

## The loop

1. **Plan:** the orchestrator writes a task (a draft) and the operator approves it (`specs/tasks.md`).
2. **Split:** a task becomes packages, each with an end state, a grade (S, M or L) and a worker. An L package is split before dispatch. Packages that share a crate or a file go to one worker in turn.
3. **Brief:** the orchestrator writes the whole brief itself. A fresh worker knows nothing, so the brief carries the role, the goal and why, the task id, the files it may edit, what is already done, what the other worker is editing, numbered steps, the narrow checks, the don'ts, and how to report.
4. **Start:** `specdev task advance <id> --as <worker>` makes the worker the task's owner. Then a fresh context (`/new`), then the brief as one prompt.
5. **Work:** the worker edits only its files and runs narrow checks.
6. **Report:** by mail, `specdev msg send --to orch --kind report`, at most 6 lines, ending with turns, tokens and minutes. When stuck: `--kind question`, and the orchestrator answers in the thread.
7. **Review:** the orchestrator reads the report and the diff, not the transcript. Small leftovers it finishes itself. It runs the full checks once per unit, and moves the task on.

## Context

- **A fresh context per package** (`/new`). A worker never carries one package's context into the next.
- **`/compact`** for a long fix round on the same package.
- **Only real command names:** an unknown slash command reaches the model as chat text and costs a turn.
- **Fallback for a stuck agent:** SIGTERM its process (the pid from `herdr pane process-info`), wait until its name leaves `herdr agent list`, then `herdr agent start` in the same pane.
- **A worker can't clear itself;** a reset always comes from outside.

## Token rules

- Briefs are complete but short. Reports are capped.
- The orchestrator reads mail and diffs, not screens; it reads the screen only when a worker went idle without a report.
- Cheap models implement and test; the orchestrator plans and reviews.
- Workers run narrow builds and tests; the full suite runs once per unit.
- Every report ends with turns, tokens and minutes, so grades can be checked against cost. Results go under the track's `## Learned`.

## Insights

- **Long-lived worker contexts were the biggest measured cost** (2026-11-25, another project): cached re-reads were about 98% of the tokens, and the two longest worker sessions alone were 45% of the run. Hence a fresh context per package.
- **File reads are most of a worker's new context;** edits are small. A brief that names the files saves the most.
- **Coordination turns** (waits, renames, screen reads) were 16% of the orchestrator's turns, and each re-reads its whole context.
- **Task files as the report channel pushed tasks over their word limit;** reports moved to mail.
- **Workers held their boundaries** when the brief said which files to edit and that state commands are the orchestrator's.

## Open

- Declared capabilities per slot (vision, browsing, paid APIs), so the orchestrator knows what it can delegate. Where role descriptions live is in `specs/ideas.md`.
- A researcher slot on demand in its own tab, or the orchestrator's own subagents.

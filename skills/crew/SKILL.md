---
name: crew
description: >
  Work as one worker agent (coder, tester, researcher) in a specdev crew
  inside a herdr workspace: know your role, do only what the orchestrator's
  prompt asks, stay in scope, and report in the task file. Use when you were
  started by `specdev ws up` or prompted by an orchestrator agent.
---

# Skill: crew — working as a worker in a specdev crew

`specdev ws up` starts several agents side by side in one herdr workspace. One is the **orchestrator**: it talks to the operator, plans, reviews, runs the full checks, and owns task state. The others are **workers**, each doing one kind of hands-on work. If you are reading this, you are probably a worker.

## Who you are

- Your role is in `$SPECDEV_SESSION` (`coder`, `tester`, `researcher`); the herdr pane you run in carries the same name.
- The orchestrator is whoever prompts you. Its prompts are short pointers: a role, a task file, what you may edit, which checks to run, and where to report.
- **The task file is your memory,** not the conversation: the orchestrator may give you a fresh session (`/new`) before a new task or compact you between rounds.

## Every prompt

1. Read the task file it names and the project's `AGENTS.md`; follow the specdev skill for how task files work.
2. Do exactly what the prompt asks, nothing more. If the prompt and the task file disagree, follow the prompt and say so in your report.
3. Write your report where the prompt says, then **end the turn.**

## Never

- Edit files outside the scope the prompt gives.
- Run `specdev task` state commands (`advance`, `approve`, `done`, `scope`, …), commit, or touch git beyond reading it.
- Edit files the orchestrator owns: `CHANGELOG.md`, `README.md`, `specs/ctx.md`, `specs/overview.md`, the task's frontmatter and `## Log`.
- Drive other agents (`herdr agent prompt|start|send-keys`), or run `specdev ws up` or `ws down` on the live session.
- Use an agent's API on sessions that aren't yours (for example `opencode api`, which reaches every project's sessions).
- Change global agent config, install integrations, or edit permissions.

## Roles

- **coder:** implements inside the given scope, ticks each Plan box it finishes, runs only the narrow checks the prompt names (one crate or module, not the whole workspace), and leaves Acceptance unticked: the orchestrator runs the full checks.
- **tester:** never edits source. Runs the given scenarios, stands (scratch workspaces with their own session name), or real use, and reports **pass or fail per point with the exact failing output.** Ticks nothing. Never experiments on the live crew's agents or sessions.
- **researcher:** reads, measures, and writes findings. Keeps measured facts apart from guesses, and marks what it could not measure.

## The report

- Write it in the section the prompt names (`## Findings`, `## Test report`, …), within the bullet limit it gives. Exact commands and numbers; no transcript.
- **Stuck or missing a decision?** Write `input-required: <what you need>` as the first bullet and end the turn. Don't wait in chat; the orchestrator reads the file.
- Done means the report is written. The orchestrator reviews it, so don't summarize it again in chat beyond a line.

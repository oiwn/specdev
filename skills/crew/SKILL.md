---
name: crew
description: >
  Work as one worker agent (worker-1, worker-2, …) in a specdev crew: the
  orchestrator's prompt is your whole brief and names your role; do only what
  it asks, stay in scope, and report done or stuck to `orch` through the
  mailbox. Use when an orchestrator prompts you with a package to do.
---

# Skill: crew — working as a worker in a specdev crew

The **orchestrator** (`orch`) plans, reviews, runs the full checks, and owns task state. You are a **worker** with a generic name (`worker-1`, `worker-2`); **each prompt gives your role for that package** (implementer, test writer, live checker, researcher). **The prompt is your whole brief:** the goal and why it matters, the files you may edit, the patterns to copy, the checks to run, and how to report. The orchestrator usually starts you on a fresh session (`/new`) for each package, so don't rely on earlier conversation.

## Every prompt

1. Read the files the prompt names first; then do exactly what it asks, nothing more. If the prompt and a file disagree, follow the prompt and say so in your report.
2. A task id in the prompt (`k7f3`)? `specdev issue brief k7f3 --as <name>` gives its goal, plan, acceptance, scope and latest comments.
3. Run only the narrow checks the prompt names (one crate or module); the orchestrator runs the full checks.
4. Report, then **end the turn.**

## Stuck

An error you can't fix in about three tries, a missing decision, or work that needs a file outside your scope: **don't guess and don't widen the scope.** Send

```sh
specdev msg send --as <name> --to orch --subject "<package> stuck" --kind question --body "<what you tried, the exact error>"
```

and end the turn. The orchestrator answers in that thread and prompts you again; read the answer with `specdev msg thread <tid> --as <name>`.

## Never

- Edit files outside the scope the prompt gives, or build in a copy of the working tree: another worker shares it, and the orchestrator keeps parallel packages in different crates.
- Run `specdev task` state commands (`advance`, `approve`, `done`, `scope`, …), commit, or touch git beyond reading it.
- Edit files the orchestrator owns: `CHANGELOG.md`, `README.md`, `specs/` (tracks, `ctx.md`, `overview.md`), task frontmatter and `## Log`.
- Drive other agents (`herdr agent prompt|start|send-keys`), restart the shared `specdev-server`, or run `specdev ws up` or `ws down` on the live session.
- Use an agent's API on sessions that aren't yours (for example `opencode api`, which reaches every project's sessions).
- Change global agent config, install integrations, or edit permissions.

## Roles, given by the prompt

- **implementer:** changes code inside the given scope and writes its tests.
- **live checker / tester:** never edits files. Runs the given scenario on the real server, stands, or real use, and reports **pass or fail per step with the exact failing output.**
- **researcher:** reads, measures, and writes findings. Keeps measured facts apart from guesses, and marks what it could not measure.

## The report

```sh
specdev msg send --as <name> --to orch --subject "<package> done" --kind report --body "<report>"
```

At most 6 lines and 2,000 characters: the files changed, the decisions the prompt asked you to name, the checks you ran with their results, and a last line `turns <n>, tokens <k>, <mins> min` (estimates are fine; say so).

---
id: 0055-crew-skills
status: dropped
scope: [skills/orchestrator, skills/crew/SKILL.md, crates/cli/src/skill.rs, skills/workspace/SKILL.md]
created: 2026-11-22
source: operator 2026-11-22: proper orchestrator and crew skills from the 0052/0053 runs; bundle behind the herdr feature
---
# Task: crew skills

## Context

0052 and 0053 ran a real crew: Claude Code as orchestrator, opencode as coder and tester, driven through the `herdr` CLI. The measured recipes are spread over `specs/herdr.md`, `specs/swarm.md`, and a draft `skills/orchestrator/SKILL.md`; `skills/crew/SKILL.md` is a placeholder. Operator decisions (2026-11-22):

- bundle both skills behind the `herdr` feature, so `specdev skill install` puts them in `.agents/skills/`, where opencode workers read them;
- the orchestrator skill gets two references for lookup material.

The orchestrator writes the skill text, coder the bundling, and tester checks the install on the stand.

## Plan

- [ ] `skills/orchestrator/SKILL.md` (about 150 lines), covering:
  - crew roles and what only the orchestrator writes;
  - herdr basics, with `ws up|down|status` building and closing the workspace;
  - the task loop with specdev, from draft to close;
  - pointer prompts;
  - the two-step wait (`/new` waits on `idle` only);
  - reports in task files;
  - context (`/new`, `/compact`, pid fallback; workers can't clear themselves; the orchestrator's context is the operator's);
  - stands;
  - when to involve the operator;
  - failure handling (`blocked`, stalled prompts, out-of-scope edits, failed checks).
- [ ] `skills/orchestrator/references/herdr.md`: the commands used with a one-line purpose each, state meanings, the pid fallback steps, the gotchas from `specs/herdr.md`, and the `[ui] window_title` tip.
- [ ] `skills/orchestrator/references/prompts.md`: role prompt templates with placeholders, from the prompts that worked:
  - coder: implement, or a fix round;
  - tester: a stand check, a live check, or a measurement;
  - researcher: findings only.
- [ ] `skills/crew/SKILL.md` (about 80 lines, for workers), covering:
  - who am I (`$SPECDEV_SESSION`, the pane label);
  - every task: read the task file and `AGENTS.md`, and do only what the prompt asks;
  - the never-list: out-of-scope edits, state commands, commits, shared files, driving other agents, live `ws up` or `ws down`, other sessions through `opencode api`;
  - each role's rules;
  - the report, then end the turn (`input-required: …` when stuck);
  - context resets between tasks.
- [ ] `skills/workspace/SKILL.md` (operator 2026-11-22), how to write a `.ws.ron`, taken from `crates/cli/src/ws/config.rs` and `specs/herdr.md` (Session file):
  - the fields: `session`, `workspace` (`label`, `cwd`), `environment`, `tabs` with `label`, `focus`, and `layout`;
  - the layout tree: `Split(Right|Down, ratio, a, b)`, `Agent(name, kind, args, env)`, `Cmd("…")`, `Shell`;
  - pane labels and `env` merging;
  - the validation rules (agent names `[a-z][a-z0-9_-]{0,31}`, ratios, one focus tab);
  - gotchas: agents start last; a command that exits closes its pane; panes opened by hand don't get `environment`;
  - a stand example with its own `session`, and how to check a file (`specdev ws status`, then `ws up --no-attach` on a scratch session).
- [ ] `crates/cli/src/skill.rs` (coder): `include_str!` the five files; add `orchestrator` (`SKILL.md`, `references/herdr.md`, `references/prompts.md`), `crew` (`SKILL.md`), and `workspace` (`SKILL.md`) to `SKILLS`, each behind `#[cfg(feature = "herdr")]`; add a `#[cfg(not(feature = "herdr"))]` test that they are absent.
- [ ] Specs: `specs/herdr.md` Build order step 4 marked done; one line for the three skills in `specs/overview.md` Architecture.

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --no-default-features
- [ ] cargo test
- [ ] cargo test --all-features
- [ ] cargo clippy --all-targets -- -D warnings
- [ ] specdev check

## Manual checks

- [ ] `skills/orchestrator/SKILL.md` and `skills/crew/SKILL.md` read right: roles, the task loop, context, and when to involve the operator. `skills/workspace/SKILL.md` matches the real `.ws.ron` format.

## Suggested checks

- Tester, on the stand:
  - `skill install --local` writes all three skills, the orchestrator one with `references/`;
  - `skill check` is clean;
  - a fresh opencode agent answers what the crew skill forbids a coder;
  - a `.ws.ron` written from the workspace skill alone passes `ws up --no-attach` on a scratch session.

## Log

- 2026-11-22 created: crew skills
- 2026-11-22 set source operator 2026-11-22: proper orchestrator and crew skills from the 0052/0053 runs; bundle behind the herdr feature
- 2026-11-22 scope add skills/orchestrator — SKILL.md rewrite plus references/herdr.md and references/prompts.md
- 2026-11-22 scope add skills/crew/SKILL.md — worker skill, replaces the placeholder
- 2026-11-22 scope add crates/cli/src/skill.rs — bundle both behind the herdr feature, plus a no-feature test
- 2026-11-22 scope add skills/workspace/SKILL.md — new: how to write .ws.ron (format, validation, examples)
- 2026-11-22 dropped: operator 2026-11-22: small change, done as a direct edit without a task

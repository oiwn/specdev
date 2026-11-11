# Tracks — continuous tasks

Design draft, 2026-11-11, for operator review (`^^^`). Nothing here is built. The hand-run trial is `specs/tracks/specdev-service.md`; the idea is in `specs/ideas.md` ("Continuous tasks").

## Why

- A task costs one approval, one scope, one log, and one archive per commit. With agents that run for hours, the operator becomes the bottleneck and `specs/tasks/` fills with small files.
- A track is ongoing work in one area kept in one file, rewritten in place. The agent works unit by unit and stops at checkpoints; the operator verifies and commits there. A track never finishes on its own; only the operator closes it.
- Evidence so far: the service track replaced 11 task files; the unplanned concurrency fix (2026-11-11) fit as one checkpoint line with no new file.
- Tasks stay for one reviewable change with its own approval. A track is for a sequence of changes in one area under one standing approval.

## File format

`specs/tracks/<slug>.md`. Frontmatter and `## Checkpoints` are owned by specdev; everything else is agent-edited prose, kept byte-for-byte by commands (same rule as `Task::render()`).

```markdown
---
id: specdev-service
status: active
created: 2026-11-10
area: [crates, docs, skills, scripts, justfile]
source: Operator 2026-11-10: one continuous task for the service work
---
# Track: specdev service

## Goal
## State          short bullets, rewritten (≤ 15)
## Decisions      short bullets, rewritten (≤ 15)
## Units          one ### per unit, in work order; the first is current
## Acceptance     shared checkboxes, run at every checkpoint
## Learned        facts measured along the way
## Checkpoints    specdev only: dated one-liners, newest first
```

- **Slug ids, no numbers.** Tracks are few and long-lived; the slug is the name.
- **Unit:** `### <name>`, one goal line, Plan checkboxes, at most five note bullets. Optional extra Acceptance boxes for that unit. Later units carry only goal and constraints; their Plan is written when they become current.
- **Area** replaces per-task scope: a few broad paths or globs, approved once with the track. Changing it is logged.
- **Checkpoint line:** `- 2026-11-11 <unit name> — <summary> (state <short hash>)`. The hash of `## State` lets the next checkpoint prove State was updated.

## Lifecycle

- Statuses: `active`, `paused`, `closed`. No stages.
- The loop: work the current unit → tick its Plan and the Acceptance → rewrite State → `specdev track checkpoint` → stop. The operator checks and commits, then says continue.
- `closed` needs the operator's approval string, like `task done`. Closed tracks move to `specs/tracks/done/`.

## CLI: `specdev track …`

Every writing command waits on the project lock and refuses rather than leave the file failing `check`, like the task commands.

- `track new <slug>` — scaffold from the template above, status `active`, created today. Only when the user asks for a track.
- `track list` — tracks with status, current unit, units left, last checkpoint.
- `track show <slug>` — goal, current unit with Plan progress, Acceptance progress, last 3 checkpoints, next step.
- `track checkpoint <slug> --summary "…"` — gates: the current unit's Plan all ticked; Acceptance (shared and the unit's own) all ticked; no open `^^^` in the file; State hash differs from the last checkpoint. Effects: removes the current unit's section, unticks the shared Acceptance for the next cycle, adds the checkpoint line. A failed gate writes nothing and names what's missing.
^^^ hmmm this is some kind of bullshit
- `track pause <slug> --reason "…"` / `track resume <slug>`.
- `track close <slug> --approval "<confirmed string>" [--dry-run]` — from active or paused; adds one CHANGELOG entry from the Goal plus the checkpoint count, moves the file to `specs/tracks/done/`.
- `track set <slug> area|source <value>` — area takes comma-separated paths; logged as a checkpoint-style line.
- `--format json|toon` like every command.

^^^ let's not have "close", such track could be handled by user

## check, fmt, quality

- `check` covers `specs/tracks/*.md`: frontmatter valid, required sections present, Checkpoints well-formed and newest first, at most one `active` track (see open questions), `ctx.md` pointing at a track that isn't active warns.
- `fmt` and the `unformatted` warning include open track files.
- New quality kind `track`: State ≤ 15 bullets, Decisions ≤ 15, a unit ≤ 5 notes, file ≤ 300 lines. Warnings unless `[quality] errors = true`, like the other kinds.
- Scope check: with no task in progress and one active track, changed files are checked against the track's `area` (plus `specs/` and `always_allowed`).

## ctx.md and the inbox

- `ctx.md` holds a one-line focus and a pointer to the track, plus `## Inbox` for new ideas. "Refresh the track" (operator's words) moves inbox items into units, decisions, or Learned and deletes them from ctx.
- specdev still never writes `ctx.md`.

## Skill rules (to add to SKILL.md once built)

- Use a track only when the user asks for one or a ctx pointer says so; never convert tasks into a track on your own.
- Work only the current unit. Stop at every checkpoint, even if the next unit is obvious.
- Rewrite State and Decisions; don't append history. History is the Checkpoints section and git.
- Never edit frontmatter or `## Checkpoints` by hand; never untick Acceptance by hand.

^^^ suggest track when appropriate, like "developing http unix socket service"

## Open questions

- Does an active track count toward the one-in-progress limit, or can a task run alongside it?
^^^ tasks can run alongside.
- Review per checkpoint: a written `## Review` for the unit (fresh session), or the operator's check is the review?
^^^ operator check 
- CHANGELOG: one entry per checkpoint, or only on close? Per checkpoint keeps release notes current; on close keeps CHANGELOG short.
^^^ one entry per checkpoint
- Should `checkpoint` delete the unit section itself (a command touching prose), or should the agent delete it and the command only verify that the first unit changed?
^^^ agent should edit track
- List tracks in `specs/tasks/_index.md`, or only through `track list`?
^^^ yes
- Milestones: how is a release (e.g. 0.5) marked inside a track — a unit with a `milestone` flag, or just a checkpoint summary?
^^^ yes 

## Migration

Once built: add frontmatter to `specs/tracks/specdev-service.md`, turn its Checkpoints into the owned format, drop its "How this file works" section (the rules live here and in the skill), and add the track commands to `references/cli.md`.


^^^ IN GENERAL: i think this too much complex we need to simplify it.


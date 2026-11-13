# Tracks — continuous tasks

Design, 2026-11-11, simplified after operator review. Built in release 0.5. Example: `specs/tracks/specdev-service.md`.

## Why

- A task costs one approval, one scope, one log, and one archive per commit. With agents that run for hours, the operator becomes the bottleneck and `specs/tasks/` fills with small files.
- A track is ongoing work in one area kept in one file, rewritten in place. The agent works unit by unit and stops at checkpoints; the operator checks and commits there.
- A track is the main way to run development. Tasks stay for one reviewable change that needs its own approval, and may run alongside a track.

## File format

`specs/tracks/<slug>.md`, plain Markdown: no frontmatter, no log, no statuses. A track is open while its file sits in `specs/tracks/`. The operator closes one by moving it to `specs/tracks/done/` or deleting it; there is no close command.

```markdown
# Track: <title>

## Goal
## State          short bullets, rewritten
## Decisions      short bullets, rewritten
## Units          one ### per unit, in work order; the first is current
## Acceptance     shared checkboxes, run at every checkpoint
## Learned        facts measured along the way
## Checkpoints    dated one-liners, newest first
```

- **Unit:** `### <name>`, a goal line, Plan checkboxes, a few note bullets. Later units carry only goal and constraints; their Plan is written when they become current.
- **Rewrite, don't append.** When a decision changes, replace the old text. When a unit lands, the agent deletes its section and updates State. History is `## Checkpoints` and git.
- **Milestones** (a release) are ordinary units or checkpoint summaries.

## The loop

1. Work the current unit; tick its Plan.
2. Run the shared Acceptance.
3. Rewrite State, delete the finished unit.
4. `specdev track checkpoint <slug> "<summary>"`.
5. Stop for the operator's check and commit, unless the operator said to run several units through. The operator's check is the review.

## Commands

- `track new <slug>` — scaffold the template. Only when the user asks for a track; the agent may suggest one for area-sized work ("build the socket service").
- `track list` — open tracks: current unit, units left, last checkpoint.
- `track show <slug>` — goal, current unit with Plan progress, Acceptance progress, last checkpoints, open remarks.
- `track checkpoint <slug> "<summary>"` — adds `- YYYY-MM-DD — <summary>` at the top of `## Checkpoints` and one CHANGELOG entry. No gates. It is the only command that writes a track; everything else in the file is kept byte-for-byte.

## check, fmt, status

- `check` warns on a track without `## Goal`, `## Units`, or `## Checkpoints`, on size over `[quality.track]` (300 lines by default), on tables and diagrams, and on unformatted files.
- `fmt` and `scan` include open tracks. `status` lists them with their current unit.
- No scope check against a track; scope stays a task concept.

## ctx.md

`ctx.md` holds a one-line focus, a pointer to the track, and optionally `## Inbox` for new ideas; "refresh the track" moves inbox items into units, decisions, or Learned. specdev never writes `ctx.md`.

## Not built

Frontmatter and statuses, pause/resume/close, checkpoint gates and state hashes, an `area` scope check, tracks in `specs/tasks/_index.md`. Add one only when real use asks for it.

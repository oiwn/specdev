# Current Task Context: service chain → release 0.5

State: in progress

## Context

Release 0.5.2 is the focus, with refactoring planned after it (`specs/roadmap.md`). The tracks:

- `specs/tracks/release.md`: what ships and how: polish, the Nix flake and binaries, docs and website, release prep, publish.
- `specs/tracks/refactoring.md` (opened 2026-12-17): crates, storage, HTTP, a runtime trait, `stats` output, god functions. Its open questions wait for the operator.
- `specs/tracks/workflow.md`: the task concept: pipeline simplification (waits for the operator's call), schema pass, agent friction.
- `specs/tracks/ui.md`: the TUI and CLI output (spec `specs/tui.md`).
- `specs/tracks/bugs.md` and `specs/tracks/documentation.md`.

Specs were folded on 2026-12-17: protocols are in `specs/protocols/`, the crew in `specs/crew.md`, the task lifecycle in `specs/tasks.md`. `factory.md`, `swarm.md`, `herdr.md` and `mailbox.md` are gone.

## Open

- Symposium's plugin sync rewrites `.agents/skills/specdev` without `references/`, so `check` reports the local skill stale; `specdev skill update` restores it until the next sync.
- Remove the stale `specdev` MCP server entry from the operator's Claude Code config (it fails to connect).
- Deleting a closed task is TUI-only (`d`): decide whether the CLI needs `specdev task delete <id>`.
- Follow-up migration: drop the legacy `task.approval` field and the `approval` task-event kind, after removing or rewriting old rows (with b3ok).
- Awaiting the operator's acceptance: 54e5, nbx4, boum, yf4s, abpi with mtbv, then qnon.
- Drafts awaiting approval: o5is, i6t3, 56ra, cw5i, b3ok, mzch, jzxs, tmnq, or3x, 63vb, 6x24.

## Inbox

New ideas for the tracks go here; "refresh the track" moves them into units, decisions, or Learned.

- **`specdev stats`** (operator 2026-12-17): code stats are part of specdev, and Rust is the first-class language. Mention both wherever specdev is described.

## Next

Operator: answer the open questions in `specs/tracks/refactoring.md`, accept or approve the tasks above, and commit the working tree. Agent: cut the refactoring units into tasks once the questions are answered; hand the approved drafts to the workers.

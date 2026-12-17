# Current Task Context: service chain → release 0.5

State: in progress

## Context

Release 0.5.2 is the focus, with refactoring planned after it (`specs/roadmap.md`). The tracks:

- `specs/tracks/release.md`: what ships and how: polish, the Nix flake and binaries, docs and website, release prep, publish.
- `specs/tracks/refactoring.md` (opened 2026-12-17): crates, storage, HTTP, a runtime trait, `stats` output, god functions. Its open questions wait for the operator.
- `specs/tracks/workflow.md`: the task concept: pipeline simplification (waits for the operator's call), schema pass, agent friction.
- `specs/tracks/ui.md`: the TUI and CLI output (spec `specs/tui.md`).
- `specs/tracks/bugs.md` and `specs/tracks/documentation.md`.

Specs were folded on 2026-12-17: protocols are in `specs/protocols/`, the crew in `specs/crew.md`, the task lifecycle in `specs/tasks.md`.

## In progress

- **or3x, docs to the website.** Done: the `/agents/` pages from `skills/`, Markdown copies and `llms.txt` (worker-2, site check passes; orch review pending). Next: wire the four guides into the site, rewriting the ~30 stale points the audit found, and document three current behaviours: a forward `task advance` keeps the moves before a failed gate; `service stop` with no server exits 0; `msg send --task` takes a task id only.

## Decided 2026-12-17 (from the docs audit)

- The server is always there; the only build choice is the embedded or remote store. Skills and help follow: jlwm.
- `msg send --task` stays task-only for now: jlwm.
- Export needs an explicit `--project` or `--all`, works from any folder, and never creates a project: ise3.
- The unused task fields (`goal`, `plan`, `acceptance`, `task.approval`, the `approval` event) go, with no legacy note: vtty.
- `task list` shows open tasks, in progress and approval first, then by priority; `--done` and `--dropped` show the rest: m4sy.
- Backup and restore get their own spec, `specs/protocols/backup.md`: kwvd.
- `service` becomes `server` everywhere: 5x5j.
- The CLI gets no `task delete` (recorded in `specs/tasks.md`).
- Symposium duplicates fixed: it read this repo's root `skills/` (the bundled source) as a workspace plugin, so every skill was installed twice and the Symposium copy took over `.agents/skills/specdev`. The root `Symposium.toml` turns off the `skills/` group and keeps only `.agents/skills`; now each skill has one copy per harness (confirmed by the operator; in CHANGELOG).
- The stale `specdev` MCP entry is gone from Claude Code (checked: no such server configured).

## Open

- Drafts awaiting approval: jlwm, ise3, vtty, m4sy, kwvd, 5x5j, o5is, i6t3, 56ra, cw5i, b3ok, mzch, jzxs, tmnq, 63vb, 6x24. Order to watch: 5x5j after or3x (same docs); vtty's store cleanup is the first case for b3ok.

## Inbox

New ideas for the tracks go here; "refresh the track" moves them into units, decisions, or Learned.

- **`specdev stats`** (operator 2026-12-17): code stats are part of specdev, and Rust is the first-class language. Mention both wherever specdev is described.

## Next

Operator: approve the drafts, answer the refactoring open questions, commit. Agent: review worker-2's site code, then hand the guide wiring of or3x to a worker; dispatch approved drafts in parallel where their files don't overlap (`specdev task next`).

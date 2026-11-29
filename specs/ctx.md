# Current Task Context: service chain → release 0.5

State: in progress

## Plan

- [x] Housekeeping: archive the 0.4.0 ctx task, refresh the roadmap and stale drafts
- [x] Merge the remaining service, research, and release tasks into one track
- [x] Batch acceptance for 0039, 0040, 0041, 0028
- [x] Track machinery design (`specs/tracks.md`): simplified after operator review; built inside the track
- [ ] Work the track's release units in one run (approved 2026-11-11); operator checks and commits at the end, then publishes 0.5

## Context

Active track: `specs/tracks/specdev-service.md` (plan, decisions, and units live there). Contract: `specs/binaries.md`.

New track: `specs/tracks/insights.md` — skill/CLI friction fixes from the `~/.specdev` call-log analysis (failure evidence at its top). TUI milestone 1 (0043) is done, plus direct fixes since (paging, pane arrows, remark edit/delete); milestone 2 is draft 0045, under operator review; the tui-realm refactor (draft 0048) goes before it. Website deploy to GitHub Pages is draft 0047. Swarm design: `specs/swarm.md`; herdr was verified hands-on (`specs/herdr.md`, Hands-on results), build steps 1–3 are done (0049–0053); this repo runs on herdr, and the orchestrator drives the crew with the `herdr` CLI (no `specdev agent` commands; 0054 dropped). Next herdr step: 4, the orchestrator and crew skills (`specs/herdr.md` Build order).

## Open

- Check that the names `specdev-api` and `specdev-server` are free on crates.io before publishing.
- Release notes must name the breaking changes: `specdev stats` needs a running server; the `decide-metal` cargo feature is gone.
- The website was never deployed (404) and its check fails on the removed `docs/mcp.md`; 0047 covers the fix, a docs refresh, and the experimental note on the decision model.
- Symposium's plugin sync rewrites `.agents/skills/specdev` without `references/`, so `check` reports the local skill stale; `specdev skill install --local` restores it until the next sync.
- Remove the stale `specdev` MCP server entry from the operator's Claude Code config (it fails to connect).
- Run `cargo agents sync` to review agent plugins after the dependency changes.
- Review the track e2e test appended to `tests/cli.rs` (added with a shell heredoc, not the edit tool).
- `specs/overview.md` is at 2282 words against its 1500 limit; trim or move detail out.
- 0043 palette check was waived: `[tui.palette]` overrides from `specdev.toml` are unit-tested but never tried in a live terminal.
- Task 0012 has a scope entry for a path that doesn't exist (`packaging/homebrew/specdev.rb`).
- Pre-release bugs are collected in the track `specs/tracks/release-bugs.md` (recording only; fixing later). The phase 0 trial is recorded in `specs/herdr.md` (Phase 0 trial).
- `specs/agent-behavior.md` and `specs/agent-workflow.md` are folded into `specs/tracks/release-bugs.md` (`## Agent friction`). Once they are deleted, repoint what still cites `specs/agent-workflow.md`: `specs/specdev_proposals.md` (Log, 2026-11-23 "workers run long or shared jobs unasked") and `specs/tracks/release-0-5-2.md` (unit 10: sources, and the "mark what landed" step).

## Inbox

New ideas for the track go here; "refresh the track" moves them into the track file.

## Next

The road to 0.5.2 is `specs/tracks/release-0-5-2.md` (compressed 2026-11-29): next is unit 1, store export and import (stored task `5ozm`), then the schema pass, the TUI package, and the move to the Pi. The task-store batch (2026-11-28) and the 2026-11-29 fixes wait for the operator's review and commit. The Markdown task drafts named below no longer apply: tasks live only in the store now.

Operator: commit 0049–0051 (closed). Then review drafts 0045 (answered remarks), 0048 (tui-realm refactor), and 0047 (approval string proposed), review and commit (0043 and 0044 closed), then publish 0.5 (specdev-service track unit "publish 0.5 — operator"). Agent: work the insights track's first unit, "skill close-out recipes".

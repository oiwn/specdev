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

New track: `specs/tracks/insights.md` — skill/CLI friction fixes from the `~/.specdev` call-log analysis (failure evidence at its top). TUI milestone 1 (0043) is done; search, task-state pane, and dashboard views are later tasks.

## Open

- Check that the names `specdev-api` and `specdev-server` are free on crates.io before publishing.
- Release notes must name the breaking changes: `specdev stats` needs a running server; the `decide-metal` cargo feature is gone.
- `website/content/docs/` still describes the MCP era; refresh it before a Pages deploy.
- Remove the stale `specdev` MCP server entry from the operator's Claude Code config (it fails to connect).
- Run `cargo agents sync` to review agent plugins after the dependency changes.
- Review the track e2e test appended to `crates/cli/tests/cli.rs` (added with a shell heredoc, not the edit tool).
- `specs/overview.md` is at 2134 words against its 1500 limit; trim or move detail out.
- 0043 palette check was waived: `[tui.palette]` overrides from `specdev.toml` are unit-tested but never tried in a live terminal.
- Task 0012 has a scope entry for a path that doesn't exist (`packaging/homebrew/specdev.rb`).

## Inbox

New ideas for the track go here; "refresh the track" moves them into the track file.

## Next

Operator: live-check and accept 0044-markdown-for-humans (in approval). Then review and commit (0043 closed; `cargo install --path crates/cli` to get `specdev tui` into the installed binary), then publish 0.5 (specdev-service track unit "publish 0.5 — operator"). Agent: work the insights track's first unit, "skill close-out recipes".

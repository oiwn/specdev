# Current Task Context: service chain → release 0.5

State: in progress

## Context

Release 0.5.2 is the focus; three tracks hold the work (merged 2026-11-30 from seven tracks and the open Markdown task drafts):

- `specs/tracks/release.md`: what ships and how: the polish window (current), the Nix flake, docs and website, release prep, publish.
- `specs/tracks/ui.md`: the TUI and CLI output; spec `specs/tui.md` (draft 2026-11-30, open questions at its end).
- `specs/tracks/workflow.md`: the task store, the pipeline simplification (waits for the operator's call), the schema pass, agent friction.

Tasks live in the store on the Pi (list them with the CLI or the TUI); `specs/tasks/` holds only the old Markdown tasks, all merged into the tracks or `specs/ideas.md`, so the operator can delete it.

## Open

- Symposium's plugin sync rewrites `.agents/skills/specdev` without `references/`, so `check` reports the local skill stale; `specdev skill update` restores it until the next sync.
- Remove the stale `specdev` MCP server entry from the operator's Claude Code config (it fails to connect).
- Run `cargo agents sync` to review agent plugins after the dependency changes.
- Review the track e2e test appended to `tests/cli.rs` (added with a shell heredoc, not the edit tool).
- Approval strings removed (2026-12-01): approval is the boolean `approved` on a stored task, set by `a` in the TUI (was `A` until fsp5) or `specdev task approve <id>`; closing takes no `--approval` either. Before using it on the Pi: `surrealkit sync` (adds `task.approved`), restart the server, `cargo install --path .` and `specdev skill update`. Drafts approved under the old string field need approving again.
- Deleting a closed task is TUI-only (`d` on a done or dropped row, task `delete-closed-task`): decide whether the CLI needs `specdev task delete <id>` as well.
- Remote-only server install reads badly (operator 2026-12-15): `cargo install --locked --path crates/server --no-default-features` says nothing about SurrealDB; the remote store should be chosen by a feature flag that cancels the embedded one. Cargo features only add, so a feature cannot switch off a default one or save its build time: the embedded engine compiles whenever `embedded` is on. Proposal: a `remote` feature that owns `protocol-ws`, giving `cargo install specdev-server --no-default-features --features remote` (with `decide` added there too), `embedded` keeps `kv-surrealkv` and is the default, and a build with neither stops with `compile_error!`. The alternative, a remote-only default and `--features embedded` for the local store, puts the long build on the users the embedded store is for. Needs the operator's call; then a small task (`crates/server/Cargo.toml`, `database.rs`, `justfile`, `docs/server.md`, `README.md`, CI).
- Follow-up migration: drop the legacy `task.approval` field and the `approval` task-event kind (`database/schema/task.surql`, `EventKind::Approval` in `crates/api/src/task.rs`), after removing or rewriting old rows.

## Inbox

New ideas for the tracks go here; "refresh the track" moves them into units, decisions, or Learned.

## Next

Operator: commit the working tree (two days of store, TUI and schema work plus this bookkeeping), delete `specs/tasks/`, then use the TUI and CLI for real in the polish window and leave remarks (in `specs/tui.md`, a track, or here under Inbox). Answer the pipeline-simplification question in `specs/tracks/workflow.md` (unit 1). Agent: the Nix flake (`release.md`, unit 2) is ready to hand to a worker; `delete-closed-task` and `readable-timeline` are done (2026-12-13), live after `cargo install --path .`, `cargo install --path crates/server` and a service restart. TUI interactions are catalogued in `specs/stories.md`. The new website (`specs/website.md`) is built and reworked (`website-ai-fancy` done 2026-12-14, `website-ui-fixes` done 2026-12-15). Done 2026-12-15: fsp5 (approve with `a`, no TUI task comments, approved mark; p4su merged into it) and `rename-project`. Open: `tui-wide-layout` (fixed configurable left pane, two-column spec view; draft with two open questions). Done 2026-12-16: `surrealdb-embedded-build` (yfb2), `embedded-store-default` (2zgr, embedded SurrealKV by default), `export-project-by-name` (vwce, plus import keeps an existing project; export `--project`/`--all` and import from any folder). Draft: `ws-session-stop` (qnon, `ws down` ends the crew and quits herdr), `release-binaries` (tmnq), `service-restart-stale` (54e5). Next feature after approval: `parallel-tasks` (several tasks in progress, owners, a task → files graph that suggests which tasks can run side by side).

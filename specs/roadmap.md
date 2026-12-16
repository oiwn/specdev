# Roadmap

Committed future direction, in rough priority order. The task pipeline ("Dark Factory", design in `specs/factory.md`) is implemented through `task done`, `check`, the quality gate, and `fmt` — see CHANGELOG.md 2026-10-03 to 2026-10-05.

## Next — release 0.5.2

Tasks in the store on the operator's Pi, the TUI as the operator's surface, a Nix flake, docs and website; a few days of polish first. Tracks: `specs/tracks/release.md` (what ships), `specs/tracks/ui.md` (spec `specs/tui.md`), `specs/tracks/workflow.md` (store, pipeline simplification, agent workflow). Release 0.5 itself was never published; 0.5.2 replaces it.

## After 0.5

- **Use it, then simplify.** Run specdev on real projects for a few weeks; the call log and each project's `specs/specdev.md` decide what to simplify in the task pipeline and which service features to keep.
- **Service, only with evidence:** one TinyJev experiment (decides 0015 ranking and 0016 complexity hints, or drops the model), code outline and call graph, spec search, evidence memory (storage decided then), a launchd/systemd unit, a per-crate publish workflow.
- **Parallel-tasks design** (#21 item 5): a design task in `ctx.md` extending `factory.md` — entity/component registry (`[entity.cli]`, `[entity.server]`), non-overlapping in-progress tasks, `plan`/graph waves for an external orchestrator. Entity shape (first-class scope unit vs path alias) decided inside the design.
- **Settings home** (operator 2026-11-22): user-level config and keys in `~/.config/specdev/` (for example `config.toml` plus a keys file), replacing the per-directory `.env` that release 0.5.2 uses for the OpenRouter key. Open: file permissions (0600), precedence over env vars, and whether the CLI or the server reads it (today only the server needs keys).
- **Research `ratatui-textarea` for TUI text input**: the maintained successor of `tui-textarea` (0.7 stopped at ratatui 0.29); `ratatui-textarea` 0.9.4 builds on ratatui 0.30's core crates. Compare it with `input.rs` once the action form needs real editing (multi-line, undo, word moves); `overview.md` rejected `tui-textarea` for the one-line composer, so adopting it needs new evidence.
- **`ws up` progress display**: show progress while `specdev ws up` builds the workspace (server start, tabs, commands, agents settling), as a progress bar or a live step list, instead of printing everything at the end. The agent-settle wait is the slow part (a few seconds, up to 60 s per agent). Text format on a terminal only; JSON/TOON stay one final report. Operator request 2026-11-22, after the first real `ws up`.
- **Delete a project from the store** (operator 2026-12-16): remove a project with all its tasks, events, links and mail, for example after moving it to another machine with export/import. Open: CLI only or the TUI too, a confirmation or `--dry-run` that shows what would go, and whether to require a fresh export first.
- **Homebrew tap** (`specs/tracks/release.md`, Later): release workflow builds and attaches per-target tarballs + checksums; formulas drafted here for the user's `oiwn/homebrew-tap` repo; `brew install oiwn/tap/specdev`. The Nix flake moved into release 0.5.2.

## Later

- **Parallel tasks** (#21 item 5): multiple in-progress tasks with non-overlapping scopes, `specdev plan` computing waves for an external orchestrator (see "Future: parallel execution" in `factory.md`). Design is queued after 0.5; implementation follows it.
- **Entity registry**: `[entity.<name>]` components (cli today, server someday) as scope units and per-entity defaults — shaped by the parallel-tasks design above.
- **Tap bump automation**: the release workflow updates `oiwn/homebrew-tap` after publishing, once the tap exists and the manual bump has proven the formula.
- **Task sizing overrides** (#18, #21 item 8): per-task limit overrides or a `kind: design` task shape, so large working-manual tasks comply without weakening global defaults.
- **Done-task scope attribution** (#20 item 1): files of a `done` task become out-of-scope errors before the tree is committed; track a pending-commit scope or warn for unclaimed changes.
- **Spec hygiene suite** (#21 items 1–4): `spec rm`, internal link checker, `specdev audit`, spec frontmatter schema validation.
- **`--format json|toon` for `init` and `skill`** (then remove `output::require_text`), run as real tasks through the pipeline.
- **Examples expansion**: a full task lifecycle plus more routing examples in `references/examples.md`, drawn from real projects.
- **Log line numbers**: `log-*` diagnostics point at the offending `## Log` line (`LogEntry` keeps its source line).
- **Replay checks `source`/`depends`**: compare them with the logged `set` values.
- **Replay-side draft-approval gate**: once no pre-0.4.0 logs remain, have `replay` enforce `draft approved` for draft → ready too, not just `advance`.
- **Scan improvements**: surface ctx checkbox progress inside `scan` too, and group `^^^` remarks by file with a one-line health summary.
- **Freshness thresholds**: warn when `ctx.md` hasn't been touched in N days while a task is marked in-progress (possible stale task).
- **Tune `[quality]` defaults** from what real tasks hit.

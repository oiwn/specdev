# Roadmap

Committed direction, in rough priority order. Maybes are in `specs/ideas.md`.

## Next — release 0.5.2

What's built since November ships after a short polish: tasks in the store (embedded SurrealKV by default, remote as an option), parallel tasks, the mailbox, the TUI as the operator's surface, `ws up` and `ws down`, export and import. The release also needs easy installs (cargo, a Nix flake, prebuilt binaries for macOS arm and Linux x86) and docs and a website that match. Track: `specs/tracks/release.md`. Release 0.5 was never published; 0.5.2 replaces it.

## After 0.5.2

- **Refactoring** (`specs/tracks/refactoring.md`):
  - split `api` into protocol and core;
  - storage behind repository traits in a crate of its own;
  - split the server's `http.rs`;
  - a maintained HTTP client;
  - a runtime trait over herdr;
  - readable `stats` output;
  - the god functions.
- **The task concept rework:** fewer stages and one evidence call (`specs/tracks/workflow.md`, unit 1), and schema migrations (b3ok).
- **The decider:** off by default, pluggable later (o5is).
- **Docs on the website,** for people and for agents (or3x).
- **Settings home** (operator 2026-11-22): user config and keys in `~/.config/specdev/`, replacing the server's `.env`. Open: permissions (0600), precedence over environment variables.
- **`ws up` progress:** show the steps live while the workspace builds; the agents settling is the slow part. Text on a terminal only.
- **Delete a project from the store** (operator 2026-12-16), for example after moving it with export and import. Open: CLI or TUI, `--dry-run`, and whether a fresh export is required first.
- **Homebrew tap:** formulas over the release tarballs for the operator's tap (`specs/tracks/release.md`, Later).

## Later

- **Tap bump automation,** once the manual bump has proven the formula.
- **Spec hygiene:** an internal link checker, `specdev audit`, and spec frontmatter validation.
- **`--format json|toon` for `init` and `skill`,** then remove `output::require_text`.
- **Examples:** a full task lifecycle and more routing examples in `references/examples.md`, drawn from real projects.
- **Scan:** ctx checkbox progress, and `^^^` remarks grouped by file with a one-line summary.
- **Freshness:** warn when `ctx.md` hasn't changed in N days while a task is in progress.
- **Tune the `[quality]` defaults** from what real work hits.
- **Research `ratatui-textarea`** for multi-line TUI input (undo, word moves), against `input.rs`.

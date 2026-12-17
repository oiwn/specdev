# AGENTS.md

<!-- BEGIN specdev -->
## specdev

This project uses **specdev** (specification-driven development). The
specdev skill is for the orchestrator or a solo agent: load it when starting a
session, continuing from specs, or picking up a task, and always read
`specs/overview.md` and `specs/ctx.md` before coding. A worker prompted by an
orchestrator follows only that prompt and the `crew` skill, and
does not load the specdev skill.
<!-- END specdev -->

## Project

- specdev is a Rust CLI plus a bundled agent skill for managing human-readable, human-editable spec and context files and keeping them sorted.
- The core idea, a map of the specs, the code map, dependencies and gotchas: `specs/overview.md`. Current task: `specs/ctx.md`. What's next: `specs/roadmap.md`. The task lifecycle: `specs/tasks.md`. Protocols: `specs/protocols/`.
- This repo dogfoods its own `specs/`; follow the specdev skill when editing them.

## Design principles

- **A tool for agents, not an orchestrator.** specdev never launches agents, never creates branches, commits, or PRs, and never generates text with a model: `specdev decide` asks the hosted Jev decision model through specdev-server, which alone holds the API key, and returns probabilities only. No local inference. Git is only ever read, by calling the `git` CLI — no `git2`/`gix` bindings.
- **Agent-agnostic.** No code or docs may assume a specific agent, harness, or CI.
- **Exception: the herdr workspace.** Behind the `herdr` cargo feature (on by default), `specdev ws up` starts the project's herdr session and the agents listed in `.ws.ron`, and `ws down` closes them. That feature is the one place specdev launches agents and assumes a harness (herdr); the core stays agent-agnostic. Design: `specs/protocols/herdr.md`, `specs/crew.md`.
- **specdev sets up the workspace; it doesn't drive it.** `specdev ws` only builds, checks, and closes the workspace. Never add commands that wrap herdr's agent operations (prompt, wait, read, send keys, reset): agents call `herdr` directly, and the `orchestrator` skill teaches how.
- **Runs no project commands.** specdev never executes tests, lints, or builds; the agent does and records the result (ticked Acceptance boxes).
- **Platforms: macOS first, then Linux.** No Windows support; don't add Windows-specific code paths.
- **Structured state goes through commands; prose stays agent-edited.** Commands rewrite only what they own (frontmatter, `## Log`, generated indexes) and must keep the rest of a file byte-for-byte.
- **Hardcoded where semantics matter.** Task statuses and stages are fixed enums, not config.

## Rust conventions

- Edition 2024. Let-chains (`if let ... && ...`) are fine and already used.
- **No `mod.rs`.** Use the modern module layout: `src/task.rs` declares `mod frontmatter;` and the child lives in `src/task/frontmatter.rs`.
- Errors: the crate-level `Error` enum (`thiserror`) in `src/main.rs`; add variants there rather than per-module error types unless a module clearly needs its own.
- Unit tests inline in each module (`#[cfg(test)] mod tests`); end-to-end binary tests in `tests/cli.rs` using `tempfile`.
- Keep dependencies minimal; justify each new crate in the task's Findings. The approved list and the reasons live in `specs/overview.md` (Dependencies).
- Reuse shared parsers instead of re-scanning Markdown per command (see the `md` module in the build plan).

## Writing specs and docs

- No Markdown tables and no ASCII diagrams — they read badly in terminal editors. Use bullets, numbered steps, and short sections.
- Soft wraps: one line per paragraph or bullet; don't hard-wrap.
- Code blocks only for literal content: file formats, commands, config, type sketches.
- Never write `^^^` (the human's marker); answer with `&&&`. Compress only when asked.
- **Never leak other projects.** Specs, tracks, stored tasks, code, tests, fixtures, commit messages, and docs never name the operator's other projects or carry their details (names, domains, file names, task ids, hosts, paths). Use neutral placeholders (`alpha`, `research/latency.md`, `db.example.net`) instead.

## Working rules

- Edit files with patch/edit tools, not ad-hoc scripts (python, sed) — edits must be reviewable.
- Deleting a file (`git rm`) or rewriting it whole with the write tool is fine; sed/python scripts are not.
- Don't rename the `specs/ctx.md` task title, archive it, or edit `CHANGELOG.md` without explicit user intent.
- If an edit is limited to named files, record follow-ups in `specs/ctx.md` instead of touching other files.
- When actual workflows reveal useful insights about specdev, TinyJev, code stats, or memory, discuss the candidate insight and evidence with the operator first. After agreement, record it in `specs/ideas.md` with the workflow, observed result, limitations, and possible follow-up. Keep hypotheses distinct from measured facts; recording an idea does not authorize a new rule, task, or implementation.

## Gotchas

- The bundled skills live in `skills/<name>/` in the layout they install to (`skills/specdev/SKILL.md` plus `skills/specdev/references/`) and are embedded via `include_str!` (`src/skill.rs`). The root package is the CLI, so they are inside it; no symlinks. Changes reach users only after `cargo install --path .` and `specdev skill install` (or `specdev skill update`, where the skills are installed already); until then `specdev skill check` reports the installed skill as stale, and `specdev check` warns `skill-stale` in a project that has the local skill.
- The `<!-- BEGIN/END specdev -->` block above is managed by `specdev init`; don't edit it by hand.
- All Markdown analysis goes through `src/md.rs` (comrak, code-block aware). Don't add line-based heading or checkbox scanning elsewhere.
- Task files are rewritten only through `Task::render()`: frontmatter and `## Log` are regenerated, the body between them is kept byte-for-byte.

## Verification

Before declaring a task done, run:

```
cargo fmt --check && cargo build && cargo test && cargo clippy --all-targets -- -D warnings
```

The pre-commit hooks in `prek.toml` run the same plus `typos` and `gitleaks`.

## Releases

- **CI publishes, not agents.** `.github/workflows/publish.yml` (Release) runs on a push to `main` that changes `Cargo.toml`, or by manual dispatch. It tests, runs `cargo publish`, then tags `vX.Y.Z` and creates a GitHub release; each step is skipped when already done, so re-runs are safe. The token is the `CRATES_IO_TOKEN` secret.
- **An agent's release prep** is: bump the versions, write `CHANGELOG.md`, run `cargo publish --dry-run` locally, and hand over. Never run `cargo publish`, push tags, or create releases yourself; the operator merges to `main`.
- **Crates publish in dependency order:** `specdev-api`, `specdev-herdr`, then `specdev-server` and `specdev`. A local dry-run of a dependent crate fails until its dependency's new version is on crates.io; that's expected.
- **Layout:** the root `Cargo.toml` is the `specdev` CLI package and the workspace; `crates/api`, `crates/herdr`, and `crates/server` are the other members. The workflow reads the CLI version from the root `Cargo.toml` and triggers on it and on `crates/*/Cargo.toml`.

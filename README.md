# specdev

[![CI](https://github.com/oiwn/specdev/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/oiwn/specdev/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/oiwn/specdev/graph/badge.svg)](https://codecov.io/gh/oiwn/specdev)
[![Crates.io](https://img.shields.io/crates/v/specdev.svg)](https://crates.io/crates/specdev)
[![License: MIT](https://img.shields.io/crates/l/specdev.svg)](https://crates.io/crates/specdev)

Specification-driven development for humans and coding agents.

Keep agentic development grounded in Markdown specs: shared context, explicit plans, and checked progress. A small CLI manages structured state, an agent skill guides the workflow, and an optional local server provides Rust code stats and advisory hosted-Jev decisions.

## Get started

```sh
cargo install specdev

# Run inside your project
specdev init
specdev skill install --local
```

For a global skill installation, use `specdev skill install` instead. Local skills live in `.agents/skills/`; global skills live in `~/.agents/skills/`. After upgrading the CLI, `specdev skill update` brings the installed skills to its version.

Ask your agent to read the specs, plan a task, or continue the current work. The skill supplies the detailed workflow; you review plans and accept results.

## A few commands

```sh
specdev task new improve-search     # Draft a task
specdev task list                   # See the work queue
specdev task show 1                 # Inspect a task and its next step
specdev track list                  # See open tracks and their current unit
specdev tui                         # Browse specs, tasks, and tracks; add remarks
specdev check                       # Check spec and task consistency
specdev status                      # See current spec health
specdev fmt                         # Format the specs
specdev skill check                 # See whether installed skills are current
specdev skill update                # Bring installed skills to the installed CLI's version
```

The CLI manages task status, scope, and history while preserving task prose. It checks for drift; your agent runs the project's tests and builds.

## Specs and tasks

`specdev init` creates the spec files and project configuration without overwriting existing files. It adds a skill pointer to `AGENTS.md`.

- **`specs/ctx.md`** is the session entry point: current focus, context shared across tasks, links to relevant tasks, and the next action.
- **`specs/overview.md`** describes the project, architecture, and durable knowledge.
- **`specs/ideas.md`** collects general ideas; **`specs/roadmap.md`** holds work you've decided to pursue.
- **`specs/tracks/`** holds tracks: ongoing work in one area, kept in one file that is rewritten in place and worked unit by unit.
- **`specs/cleanup.md`** holds code cleanup notes.

Tasks follow `draft -> ready -> implement -> verify -> review -> approval -> done`, with a `fix` loop for failures or revisions. You approve the plan and accept the result; commands maintain the structured state. Small fixes can stay direct edits without a task file.

Tracks are the lighter way to run longer work: the agent works the current unit, runs the shared acceptance commands, records a checkpoint with `specdev track checkpoint`, and stops for your check and commit. No stages, no per-change approval.

## Terminal view and crews

`specdev tui` browses specs, tasks, and tracks in a terminal and adds one-line `^^^` remarks. `[tui]` in `specdev.toml` sets its confirmations and `[tui.palette]` colors; see [configuration](docs/configuration.md#tui-viewer).

`specdev ws up` builds a herdr workspace from `.ws.ron`: tabs, panes, commands, and the agents of a crew. `specdev ws status` compares the file with what herdr holds, and `specdev ws down` closes every pane and process in it. The bundled `workspace`, `orchestrator`, and `crew` skills teach the agents their parts; `specdev skill install` installs them with the main skill.

## CLI and optional server

**`specdev`** works on local files without a server or a key. The bundled skill teaches agents how to work with those specs and tasks.

**`specdev-server`** runs separately. It computes per-function Rust code stats (complexity, nesting, length), cached per file, and sends decisions to hosted Jev on OpenRouter. The CLI talks to it over HTTP + JSON on a Unix socket that only your user can open; there is no network port. The server holds the API key from `.env` in the directory where `specdev service start` runs; nothing downloads and there is no `prepare` step. Without a key, code stats still work and `decide` answers `decider_unconfigured`. Stored tasks, projects, and mail live in an embedded SurrealDB store in `~/.specdev/db`, with nothing to set up; a remote SurrealDB is the advanced setup, and `cargo install specdev-server --no-default-features` builds the small server for it.

Jev decisions are **experimental** and advisory only: results include probabilities and confidence, never approve or change a task, and we are still finding where they fit into the workflow.

```sh
cargo install specdev-server
printf 'OPENROUTER_API_KEY=...\n' > .env
specdev service start               # run it in the background
specdev stats src                   # code stats for this project
specdev service stop
```

See [server setup](docs/server.md) for installation, startup, and the API.

## Background

Independent academic work has arrived at the same pattern. Nguyen & Nguyen, [*SDAD: Spec-Driven Agentic Development for the AI-Native SDLC*](https://arxiv.org/abs/2608.20341) (arXiv:2608.20341, 2026), argue that agentic coding moves engineering discipline upstream: specs as the authoritative input to agents, explicit gates, independent verification, and human sign-off. specdev is a working tool for that workflow.

## Documentation

- Website: [oiwn.github.io/specdev](https://oiwn.github.io/specdev/) (deployment prepared; first publication pending).
- [CLI commands and task workflow](docs/commands.md)
- [Configuration](docs/configuration.md)
- [Local server](docs/server.md)
- [Agent skill](skills/specdev/SKILL.md) and [workflow examples](skills/specdev/references/examples.md)

## License

MIT

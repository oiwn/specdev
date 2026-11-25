# Getting started

specdev keeps project context and task plans in Markdown files that humans and coding agents can both read. The CLI manages structured task state; the bundled skill guides your agent through the workflow.

## Install the CLI

Install with a recent stable Rust toolchain:

```sh
cargo install specdev
```

From a repository checkout, use `cargo install --path .`. The spec workflow works without the server or a key.

## Set up your project

Run these commands from your project root:

```sh
specdev init
specdev skill install --local
```

`init` creates missing spec files and project configuration, and adds a skill pointer to `AGENTS.md`. Existing files are preserved. The local skill installs into `.agents/skills/`; omit `--local` to install globally instead. After upgrading the CLI, `specdev skill update` brings the installed skills to its version, and `specdev check` warns when the local skill is stale.

## Give your agent a starting point

Describe your project in `specs/overview.md`. Put the current focus, shared context, task links, and next action in `specs/ctx.md`. Ask your agent to read both before planning or changing code.

For well-defined work, ask your agent to create a task with a plan, scope, and acceptance checks. Review the draft, let the agent implement and verify it, then accept the result. Small direct fixes do not require a task file. For longer work in one area, ask for a track: one file the agent works unit by unit, stopping at checkpoints for your check and commit.

## Check the work

```sh
specdev task list
specdev status
specdev check
```

The CLI checks the recorded state. Your agent runs the project's builds and tests. See [commands and task workflow](commands.md) for the full pipeline and [configuration](configuration.md) to tailor checks to your project.

For a terminal view, run `specdev tui` to browse specs, tasks, and tracks, and to add one-line `^^^` remarks. It reads the `[tui]` keys in `specdev.toml` for its confirmations and colors; see [configuration](configuration.md#tui-viewer).

## Optional local server

The separate `specdev-server` adds Rust code stats (`specdev stats`) and decisions from hosted Jev on OpenRouter (`specdev decide`). It is optional; the spec workflow stands on its own. Install it with `cargo install specdev-server`, put `OPENROUTER_API_KEY=...` in a `.env` in the directory where you run `specdev service start`, then start it; there is nothing to download or prepare. Without a key the server still serves code stats and `decide` returns `decider_unconfigured`.

Jev decisions are **experimental**: they are advisory only, and we are still finding the places where they fit into the workflow. See [server setup](server.md).

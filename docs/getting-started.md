# Getting started

specdev keeps project context and task plans in Markdown files that humans and coding agents can both read. The CLI manages structured task state; the bundled skill guides your agent through the workflow.

## Install the CLI

Install with a recent stable Rust toolchain:

```sh
cargo install specdev
```

From a repository checkout, use `cargo install --path crates/cli`. The CLI works without the MCP server or model weights.

## Set up your project

Run these commands from your project root:

```sh
specdev init
specdev skill install --local
```

`init` creates missing spec files and project configuration, and adds a skill pointer to `AGENTS.md`. Existing files are preserved. The local skill installs into `.agents/skills/`; omit `--local` to install globally instead.

## Give your agent a starting point

Describe your project in `specs/overview.md`. Put the current focus, shared context, task links, and next action in `specs/ctx.md`. Ask your agent to read both before planning or changing code.

For well-defined work, ask your agent to create a task with a plan, scope, and acceptance checks. Review the draft, let the agent implement and verify it, then accept the result. Small direct fixes do not require a task file.

## Check the work

```sh
specdev task list
specdev status
specdev check
```

The CLI checks the recorded state. Your agent runs the project's builds and tests. See [commands and task workflow](commands.md) for the full pipeline and [configuration](configuration.md) to tailor checks to your project.

## Optional local inference

The separate `specdev-server` adds local advisory decision-model inference. It is optional; the CLI and spec workflow stand on their own. Follow [server setup](server.md) when you need it.

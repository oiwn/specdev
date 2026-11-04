# specdev

[![CI](https://github.com/oiwn/specdev/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/oiwn/specdev/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/oiwn/specdev/graph/badge.svg)](https://codecov.io/gh/oiwn/specdev)
[![Crates.io](https://img.shields.io/crates/v/specdev.svg)](https://crates.io/crates/specdev)
[![License: MIT](https://img.shields.io/crates/l/specdev.svg)](https://crates.io/crates/specdev)

Specification-driven development toolkit for humans and AI agents.

`specdev` is a CLI and an agent skill that keep project work organized around Markdown specs. The CLI scaffolds the spec files, owns the structured state of tasks (status, stage, scope, history), and checks that everything stays in order. The skill teaches any coding agent how to read and update specs, run tasks through the pipeline, and route each piece of content to its home.

## Why

To organize the workflow and keep everything in order. A project's knowledge is spread across what is being done now, what comes next, what was decided, and what is known to bite. specdev gives each of these one home and a fixed path between them, so humans and agents work from the same current picture:

- **Content routing** — every kind of note has one file it belongs in, and it moves forward as it matures: idea → roadmap → active work → changelog.
- **Checkbox plans** — active work carries an explicit plan, a checkable definition of "done".
- **Commands for state, checks for drift** — task status, scope, and history change only through `specdev task …` commands, and `specdev check` catches anything that slipped out of order.

## Install

```bash
cargo install specdev
```

## Quick start

```bash
# Scaffold specs/, specdev.toml, and the root files in your project
specdev init

# Install the agent skill globally
specdev skill install
```

This creates:

```
specs/
  overview.md    # durable project overview (+ Gotchas/Knowledge home)
  ctx.md         # working context: current focus, pointer to the active task, context shared across tasks (header-only when idle)
  roadmap.md     # committed future direction
  ideas.md       # uncommitted backlog
  cleanup.md     # code-smell notes (read on demand)
  tasks/         # one file per task, managed by `specdev task …`; finished tasks move to tasks/done/
CHANGELOG.md     # completed work (archive destination)
AGENTS.md        # minimal pointer to the specdev skill (auto-added)
specdev.toml     # project config: task contract, scope allowlist, quality limits
```

`init` never overwrites: every file is write-if-missing, and an existing `AGENTS.md` gets a small specdev section appended (wrapped in `<!-- BEGIN/END specdev -->` markers, so re-running is idempotent). Re-run it any time to fill in missing pieces.

The skill installs to `~/.agents/skills/specdev/SKILL.md`, where any [Agent Skills](https://agentskills.io)-compatible agent will find it.

## Two ways to track work

- **`ctx.md`** — the working context. Design work and big, fuzzy work run here directly, with a checkbox plan, through the ideas → roadmap → ctx → changelog loop. When a task file is active, `ctx.md` just points at it.
- **Task files** (`specs/tasks/<id>.md`) — one well-defined piece of work, sized to land as one commit. specdev owns its frontmatter and `## Log`; the agent and the human own the prose. It moves through a fixed pipeline, one task in progress at a time. Tasks are explicit by default: the skill creates one only when you ask, and small fixes are direct edits (`[task] explicit_only = false` restores a task per change).

## The task pipeline

Happy path: draft → ready → implement → verify → review → approval → done. Failures loop through fix.

1. **draft** — `specdev task new <slug>`; the agent declares `scope` and writes Plan and Acceptance; the human reviews with `^^^` remarks. The human's approval is recorded with `specdev task approve <id> --note "<their words>"`, then `specdev task advance` → ready (refused while remarks are open or without the recorded approval; records the approved scope).
2. **ready** — queued; `advance` starts it when no other task is in progress.
3. **implement** — code inside `scope` only; new files are declared first with `specdev task scope <id> add <path>... --reason "…"`. Files already dirty when the task starts are its baseline and don't count against scope until edited again. All Plan boxes ticked → verify.
4. **verify** — the agent runs the Acceptance commands and ticks what passed (specdev runs nothing itself). All ticked → review; failures → `--to fix` (a repair attempt).
5. **review** — the diff is judged against Plan and scope; `## Review` is written (required to leave review). Approve → approval; changes → fix (a revision).

When the work is done, `specdev task advance <id> --to approval` walks implement → verify → review → approval in one call, checking every gate and logging every step.
6. **fix** — address the review, feedback, or failure; back to verify. Past `max_attempts` failed verifies the task is blocked automatically; revisions don't count.
7. **approval** — the agent shows the result; the user accepts it in plain words ("looks good"). Other tasks can start meanwhile.
8. **done** — `specdev task done <id>... --approval "<quote>"`: logs the approval, archives to `tasks/done/`, writes a CHANGELOG entry from the one-line `## Summary`. Done means accepted, not merged: close tasks before the final PR commit, then commit, merge, and deploy.

A task with a real obstacle can be blocked with `specdev task block <id> --reason "…"`; the human decides where it goes next. Waiting for a merge is not blocked. specdev never writes to git and never runs project commands — branches, commits, PRs, and tests stay with you and your agent.

## CLI commands

All commands run from the project root. The global `--format json|toon` flag gives machine-readable output (for `check`, `task`, `fmt`, `scan`, `status`, `list`); task ids accept the full id, the number (`7`), or the slug.

### Setup

- `specdev init` — scaffold the files above; safe to re-run.
- `specdev skill install [--local]` — install the agent skill globally (`~/.agents/skills/specdev/`) or into the project (`.agents/skills/specdev/`).
- `specdev skill check` — report whether installed skills are up to date, stale, or locally modified.

### Experimental skills (installed with the rest)

`specdev skill install [--local]` installs the core skill plus the two experimental ones; `specdev skill check` covers all three:

- **decide** — consult the local decision model through the separate `specdev-mcp` service for small judgments. Probabilities and confidence are always shown; every use is logged with its outcome.
- **code-health** — run `specdev stats`, read hotspots as candidates, and derive which rules this project actually needs from its own distribution. Rules are adopted because data argues for them.

### Tasks

- `specdev task new <slug>` — create a draft task file (next free number) with the sections from `specdev.toml`.
- `specdev task list` — open tasks in queue order: active, ready, draft, blocked.
- `specdev task show <id>` — state, scope, plan progress, log, and the next step.
- `specdev task advance <id> [--to <target>]` — move to the next stage, or to `draft`, `ready`, `approval`, or a stage (`implement`, `verify`, `review`, `fix`). A later stage on the happy path is walked to step by step (never out of draft); a failing gate stops the walk and writes nothing. Gates: a recorded `task approve` and no open `^^^` for draft → ready, Plan ticked for implement → verify, Acceptance ticked for verify → review, `## Review` written for review → approval, one task in progress. Entering in-progress records a baseline of files already changed outside the scope.
- `specdev task approve <id> [--note "<quote>"]` — record the human's approval of a draft (their words); required before draft → ready.
- `specdev task block <id> --reason "…"` — block a task on a real obstacle.
- `specdev task set <id> <field> <value>` — plain fields: `source`, `grade`, `depends` (comma-separated ids), and extra fields from `specdev.toml`; `""` clears.
- `specdev task scope <id> add <path>... --reason "…"` / `specdev task scope <id> rm <path> [--reason "…"]` — change the scope; every change is logged.
- `specdev task done <id>... [--approval "<quote>"] [--dry-run]` — close accepted tasks (each needs `## Summary` and every `## Manual checks` box resolved). All are checked first; one blocker closes nothing. A retry never duplicates a CHANGELOG entry.
- `specdev task index` — regenerate `specs/tasks/_index.md`.

Every state command rewrites only the frontmatter and appends to `## Log`, and refuses a change that would make `specdev check` fail:

```
$ specdev task advance 1
0001-status-freshness — ready → in-progress/implement

$ specdev task advance 1 --to approval
error: stopped at `in-progress/implement → in-progress/verify`: `0001-status-freshness`: 1 of 1 `## Plan` items unticked; tick them before moving on

$ specdev task advance 1 --to approval
0001-status-freshness — in-progress/implement → approval (via in-progress/verify, in-progress/review)
```

Text output is one line per move; `--format json` adds the log lines and the regenerated index.

### Checking

- `specdev check` — validate everything; errors exit 1, warnings don't:
  - task contract: required sections, fields, ids, `depends`;
  - log consistency: each task's frontmatter must match what its own `## Log` replays to, so hand edits are caught without git;
  - one task in progress; `_index.md` up to date;
  - scope: files changed in git outside the in-progress task's `scope`, or with none in progress, outside every approval task's scope (anything under `specs/`, `[scope] always_allowed`, and unchanged baseline files are exempt). Working-tree violations are errors, unless `[task] explicit_only = true` (the default) — then warnings, so a small direct fix doesn't force a task into existence; `check --staged` always warns. When the file is in another open task's scope, the message names it;
  - quality gate: size and plan limits per file kind — tasks measured against their declared `grade` (`[quality.grade.<name>]`; default `tiny`/`huge` ship) — plus the optional no-tables rule;
  - formatting, the `ctx.md` header invariant, and the `ctx.md` warnings from `status`;
  - a drifted local skill install warns `skill-stale` (stale version stamp, modified, or missing files in `.agents/skills/specdev/` — fix with `specdev skill install --local`).
- Errors print first. Size warnings for files without uncommitted changes collapse into one line; `--verbose` lists them.
- `specdev check --staged` — the same, checking only staged files against the scope, as warnings; meant for a pre-commit hook.

```
$ specdev check
specs/tasks/0001-status-freshness.md: error[log-mismatch]: frontmatter status is `in-progress/review` but the log replays to `in-progress/implement`; change state with specdev commands, not by hand
specs/tasks/_index.md: error[index-stale]: out of date; run `specdev task index`
2 errors, 0 warnings
```

- `specdev fmt [<file>...] [--check]` — normalize Markdown in `specs/` and open task files: unwrap hard-wrapped paragraphs into soft wraps, `-` bullets, blank lines around headings. Code blocks, tables, links, and `^^^`/`&&&` lines stay as written. Explicit paths must be inside that set — `fmt` never touches unrelated files. `--check` reports without writing and exits 1 when something needs formatting (CI/hooks).

### Inspecting

- `specdev scan` — `^^^` remarks across `specs/` and open task files, resolved (with an adjacent `&&&` answer) or open.
- `specdev status` — spec file health: line counts, last modified, marker counts, `ctx.md` plan progress, and warnings (archive nudge, forbidden content in `ctx.md`, missing root files).
- `specdev list [--stats]` — spec files with their first header and line count; `--stats` adds headings by level, checkboxes, open remarks, words, lines, code blocks, and tables.
- `specdev stats <paths...>` — per-function code stats for Rust sources (files or directories walked for `.rs`): cyclomatic complexity, max nesting depth, fn length. Hotspot functions are flagged against `[stats.rust]` thresholds — a refactoring signal; the command always exits 0 and gates nothing. `--format json|toon` gives the same data to agents.
- Inference is owned by `specdev-mcp`. The CLI no longer provides `decide` or inference features. The MCP `decide` tool accepts state/questions and returns complete probabilities, top choice, confidence, and scores. Decisions remain advisory.

### Separate CLI and MCP installation

Install the CLI with `cargo install --path crates/cli`. It works without a service or model. Default workspace builds select only this package.

Install inference with `cargo install --path crates/mcp --features decide-metal`. Run `specdev-mcp prepare` explicitly to download model assets. Set `SPECDEV_MCP_TOKEN` to a local secret and run `specdev-mcp`; set `SPECDEV_MCP_DEVICE=metal` to use the GPU (CPU is the default). The service listens on loopback port 3847; override with `SPECDEV_MCP_PORT`. Stop with Ctrl-C. Tool calls never download models.

The root `.mcp.json` connects Pi to `/mcp` and selects protocol 2026-07-28 explicitly. Export the same token before starting Pi. Tools are `server_status` and `decide`. Legacy protocol clients are unsupported.

Optional server settings: `SPECDEV_MCP_PRELOAD=1` loads cached weights at startup, `SPECDEV_MCP_QUEUE_CAPACITY` bounds waiting requests (default 8), and `SPECDEV_MCP_TIMEOUT_SECONDS` sets the request deadline (default 30). Status remains responsive during loading/inference and reports device, load count, active/waiting work, and separate load/queue/inference timings. Expired or cancelled queued requests are skipped; running device operations finish before shutdown and are not forcibly interrupted.

For explicit golden parity, start the release MCP service, then run `cargo run -p specdev-mcp --release --example parity` with the same token and optional `SPECDEV_MCP_URL`. This uses curl to compare every probability through HTTP without reloading weights per case. Normal tests are model-free.

```
$ specdev status
Core spec files:
  [OK] overview.md      79 lines  1h ago     11 markers (1 open)
  [OK] ctx.md           22 lines  2h ago
       task progress: 4/4 steps done
  [OK] roadmap.md       18 lines  2h ago
  [OK] ideas.md          9 lines  2h ago

Markers: 1 open, 10 resolved

Warnings:
  - ctx.md: all 4 plan steps are checked. Confirm with the user that the whole task is done before archiving.
```

## Configuration

`specdev.toml` (written by `init`; every key is optional and falls back to the default shown):

```toml
[task]
required_sections = ["Plan", "Acceptance"]   # `task new` creates them; `check` requires them
optional_sections = ["Summary", "Manual checks", "Context", "Findings", "Review", "Spec updates"]
extra_fields = []                            # project-specific frontmatter fields for `task set`
explicit_only = true                         # tasks only when the user asks; out-of-scope warns instead of erroring

[pipeline]
max_attempts = 3                             # failed verifies before the task is blocked; revisions don't count

[acceptance]
default = []                                 # pre-filled Acceptance items, e.g. ["cargo test"]

[scope]
always_allowed = []                          # globs never counted against a task's scope, e.g. ["Cargo.lock"]

[quality]
errors = false                               # true: quality violations fail `check`
forbid_tables = false                        # flag Markdown tables and ASCII diagrams

[quality.task]                               # the default grade; omitted keys keep their defaults; 0 turns a limit off
max_lines = 150
max_words = 1000                             # catches soft-wrapped files whose line count stays low
max_plan_steps = 8
max_scope = 6

[quality.grade.tiny]                         # size grades: `specdev task set <id> grade <name>`
max_lines = 80
max_words = 500
max_plan_steps = 5
max_scope = 3

[quality.grade.huge]                         # for user-mandated umbrella/working-manual tasks
max_lines = 300
max_words = 2500
max_plan_steps = 12
max_scope = 12

[quality.ctx]
max_lines = 120
max_words = 600

[quality.overview]
max_lines = 200
max_words = 1500

[quality.changelog]
max_lines = 400
max_words = 3000

[stats.rust]
complexity_warn = 10        # hotspot at (and above) this cyclomatic complexity
nesting_warn = 4            # hotspot at (and above) this nesting depth
length_warn = 60            # hotspot at (and above) this fn length in lines
```

`specdev list --stats` shows words, lines, and the other metrics per file.

## The spec workflow

The agent skill (`skills/SKILL.md`) is the full reference; this is the short version.

- **The loop:** `ideas.md` (uncommitted) → `roadmap.md` (committed) → `ctx.md` or `specs/tasks/` (active) → `CHANGELOG.md` (done).
- **Routing:** durable knowledge and gotchas go to `overview.md`, future work to `roadmap.md` or `ideas.md`, finished work to `CHANGELOG.md`. `ctx.md` holds no deferred items, roadmap pointers, or gotchas.
- **Formatting:** specs are read in terminal editors — bullets and short sections, soft wraps, no Markdown tables or ASCII diagrams, code blocks only for literal content.

### ctx.md — the working context

```md
# Current Task Context: <one line>
State: <not started | in progress | blocked>
## Plan
- [ ] step one
- [ ] step two
## Findings      # optional — research/results when the next step is evaluate/discuss
## Context
<what the current unchecked step needs; or a pointer to the active task file>
## Next
<the immediate next action>
```

Concise and **decision-relevant, not minimal**. The header is the task identity; the no-task state is header-only. Tick boxes as you go; archive only on explicit request, once the whole titled task is done (the `status` nudge means confirm, not auto-archive).

### Markers

- `^^^` — a human remark, question, correction, or TODO in a spec or task file.
- `&&&` — the agent's answer, next to the remark it addresses.

Both stay until the human asks to compress them into the prose. Approving a draft task counts as that request for that task.

## Agent skill

The bundled skill (`skills/SKILL.md`) follows the [Agent Skills specification](https://agentskills.io). It teaches agents to:

1. Start each session with `specs/overview.md`, `specs/ctx.md`, and `specdev check`.
2. Route content to its home and keep `ctx.md` narrow.
3. Run task files through the pipeline with `specdev task …` commands — never by hand-editing frontmatter or the log.
4. Declare scope before touching files, run the Acceptance commands themselves, and stop at approval.
5. Address `^^^` remarks before writing code, and compress them only on request.

The skill's `references/` directory holds on-demand material: `examples.md` (before/after editing examples) and `config.md` (the full `specdev.toml` reference — read it before changing the project's config). After upgrading specdev, re-run `specdev skill install` (`specdev skill check` tells you when it's stale).

## License

MIT

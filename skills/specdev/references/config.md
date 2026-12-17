# specdev.toml Reference

Read this before editing `specdev.toml`. The file is the project's stored-task contract and local workflow settings; every key changes agent behavior, and unknown keys are rejected (a typo fails loudly instead of silently doing nothing). Current values for this project live in the file itself; `specdev init` writes a fully commented template.

## Rules that apply everywhere

- **Missing means default.** A missing `specdev.toml`, section, or key falls back to the built-in default. Copy only what you change.
- **Omitted keys inherit.** Inside a limits table, a key you don't set keeps its default. Set a key to `0` to turn that limit off entirely.
- **Unknown keys are rejected.** If `specdev` errors on the config, the key doesn't exist — check the spelling against this file.
- **Nothing here is agent-secret.** The agent reads this file the same way you do; the contract works because both sides see it.

## `[task]` — the stored-body contract

```toml
[task]
required_sections = ["Plan", "Acceptance"]
optional_sections = ["Summary", "Manual checks", "Context", "Findings", "Review", "Spec updates"]
```

- **`required_sections`** — every stored task body must have these `##` sections. `task new` creates them, and body edits are refused if one is missing.
- **`optional_sections`** — sections the body validator knows but does not require. Any other `##` section is refused; add a genuinely needed section here. `## Log`, YAML frontmatter, and `# Task:` title lines are never valid in a stored body.

Removed and rejected: `[task] extra_fields`, `[task] explicit_only`, `[quality.task]`, and `[quality.grade.*]`.

A task's `grade` is free text with no configured limits; no grade names or per-grade size tables are defined.

## `[pipeline]` — repair budget and parallel work

```toml
[pipeline]
max_attempts = 3
max_in_progress = 0
```

**`max_attempts`** caps failed verifies: each `verify → fix` move counts, and past the cap the server blocks the task instead of looping. Revisions (review notes, user feedback) never count — new or changed work is not a failure.

**`max_in_progress`** caps how many tasks of one project may be in progress at once. `0` (the default) is unlimited: parallel work is kept apart by the files each task's scope covers, not by a single slot. `1` restores one task at a time. A start (ready → in-progress) past the cap is refused with `2 tasks in progress; [pipeline] max_in_progress is 2 (0 = unlimited)`; tasks in approval never count, and a reason for a file overlap (`task advance --overlap`) is no way past it. The value is a whole number from 0 up; anything else is a config error.

## `[acceptance]` — pre-filled checks

```toml
[acceptance]
default = ["cargo test"]
```

**`default`** items are written into every new task's `## Acceptance` by `task new`. Put here whatever the repo's hooks and CI run. specdev never executes them; the agent does, and ticks only what it ran. The built-in default is empty.

## `[scope]` — what never counts as out of scope

```toml
[scope]
always_allowed = ["Cargo.lock", "Cargo.toml"]
```

**`always_allowed`** globs are exempt from the scope check, on top of everything under `specs/` and specdev's own files (`CHANGELOG.md`). Use it for files any task may touch incidentally; prefer exact paths over broad globs. The built-in default is empty.

## `[quality]` — local file limits and content rules

```toml
[quality]
errors = false
forbid_tables = false

[quality.track]
max_lines = 300
max_words = 3000

[quality.ctx]
max_lines = 120
max_words = 600

[quality.overview]
max_lines = 200
max_words = 1500

[quality.changelog]
max_lines = 400
max_words = 3000
```

- **`errors`** — `false` (default): quality violations are warnings. `true`: they become errors in `specdev check`. Task state commands enforce body and pipeline gates, not these file-size thresholds.
- **`forbid_tables`** — flag Markdown tables and ASCII box diagrams in `specs/`, open tracks, and `CHANGELOG.md`; they read badly in terminal editors.
- **Kind tables** — `track` (open tracks in `specs/tracks/`), `ctx`, `overview`, and `changelog`; other `specs/*.md` get only the table rule. The only metrics are lines and words. Stored task bodies have no quality table or grade-specific limits.

## `[stats.rust]` — code-stat hotspots

```toml
[stats.rust]
complexity_warn = 10
nesting_warn = 4
length_warn = 60
```

The three thresholds flag functions at or above a cyclomatic complexity, nesting depth, or line length in `specdev stats`. They are signal only, never a gate or a task acceptance check.

## `[log]` — the call log

```toml
[log]
calls = true
```

- Calls go to `~/.specdev/logs/calls-YYYY-MM.jsonl` as event envelopes (message bodies as lengths); see `references/cli.md` (Call log). `false` stops it for this project; `SPECDEV_CALL_LOG=0` stops it everywhere. Turning it off is the user's choice: don't change it to hide calls.

## `[tui]` — the viewer

```toml
[tui]
confirm_delete = true
confirm_quit = true

[tui.palette]
remark = "#ff875f"
answer = "#5fd7ff"
selection = "#ffd75f"
```

- **`confirm_delete`** — ask y/n before `d` deletes a `^^^` remark (default `true`).
- **`confirm_quit`** — ask y/n before `q` or Esc quits (default `true`).
- **Palette keys** — `heading` (also group headers), `muted`, `frontmatter`, `code`, `checkbox_done`, `checkbox_open`, `remark`, `answer`, `selection` (the cursor bar, drawn with black text), `dialog`, `border`, and the stored-task status dots `task_draft`, `task_ready`, `task_in_progress`, `task_approval`, `task_blocked`, `task_done`, and `task_dropped`. Each value is a color name (`yellow`, `light red`, `dark gray`, …) or `#rrggbb`; unknown keys and unknown colors fail at startup with the key named. Copy only what you change.
- **Themes and layering** — four built-in themes (`default`, `light`, `high-contrast`, `calm`), picked through the command palette in `specdev tui` (`Ctrl+P` → "Switch theme") and saved per user in `~/.specdev/tui.toml` (`$SPECDEV_HOME/tui.toml`). Keys set in `[tui.palette]` win over the theme, and the theme wins over `default`. A missing file means `default`; an unknown or malformed file falls back to `default` with a status-bar warning.

## Recipes

- **A custom body section:** add its name to `[task] optional_sections`, then use it in stored task bodies.
- **Repo-wide Acceptance:** put the exact hook and CI commands in `[acceptance] default` so every new task starts with them.
- **Local Markdown discipline:** set `[quality] forbid_tables = true`, or tune one file kind's line and word limits.
- **Minimal repo:** no file at all — every default applies; add the file only when a default is wrong for this project.
- **One task at a time:** set `[pipeline] max_in_progress = 1`; a second start is then refused until the first task leaves in-progress.

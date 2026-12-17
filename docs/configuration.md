# Configuration

`specdev init` writes a commented `specdev.toml`. Every key is optional; missing values use built-in defaults. Unknown keys are rejected. Inside a limits section, omitted keys retain defaults and `0` disables a limit.

## Task contract

```toml
[task]
required_sections = ["Plan", "Acceptance"]
optional_sections = [
  "Summary", "Manual checks", "Context", "Findings",
  "Review", "Spec updates",
]
extra_fields = []
explicit_only = true

[pipeline]
max_attempts = 3
max_in_progress = 0

[acceptance]
default = []

[scope]
always_allowed = []
```

- `required_sections` are created by `task new` and required by `check`.
- `optional_sections` names recognized sections; other body prose is allowed.
- `extra_fields` declares project-specific frontmatter fields for `task set`.
- `explicit_only = true` keeps small direct fixes task-free and makes working-tree scope findings warnings. Set it to `false` for task-per-change discipline and scope errors. Staged scope findings remain warnings.
- `max_attempts` limits failed verification cycles; review revisions do not count.
- `max_in_progress` limits how many tasks may be in progress at once; `0` (the default) is unlimited and `1` is one task at a time. A start past the limit is refused with the count and the setting, such as `2 tasks in progress; [pipeline] max_in_progress is 2 (0 = unlimited)`. Tasks in approval don't count.
- `acceptance.default` pre-fills new tasks with check commands, such as `["cargo test"]`. The agent runs them; specdev never does.
- `always_allowed` lists paths or globs exempt from task scope checks. Files under `specs/` and the root `CHANGELOG.md` are already exempt.

## Quality limits

These are the built-in defaults:

```toml
[quality]
errors = false
forbid_tables = false

[quality.task]
max_lines = 150
max_words = 1000
max_plan_steps = 8
max_scope = 6

[quality.grade.tiny]
max_lines = 80
max_words = 500
max_plan_steps = 5
max_scope = 3

[quality.grade.huge]
max_lines = 300
max_words = 2500
max_plan_steps = 12
max_scope = 12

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

Quality findings are warnings unless `errors = true`. `forbid_tables` flags Markdown tables and ASCII box diagrams in specs, task files, and tracks. `[quality.track]` applies to open tracks in `specs/tracks/`.

Task grades let a task declare a different size budget with `specdev task set <id> grade <name>`. Define additional grades under `[quality.grade.<name>]`. Grade values override the task defaults; omitted values inherit from `[quality.task]`. Prefer smaller tasks with dependencies over routinely raising limits.

## Rust code stats

```toml
[stats.rust]
complexity_warn = 10
nesting_warn = 4
length_warn = 60
```

`specdev stats` flags functions at or above these thresholds. The metrics come from `specdev-server`; the CLI applies the thresholds. These are inspection signals and do not fail a check or justify a refactor by themselves.

## Call log

```toml
[log]
calls = true
```

Every `specdev` call is recorded in `~/.specdev/logs/calls-YYYY-MM.jsonl` (see [call log](commands.md#call-log)). `calls = false` stops recording calls made in this project; `SPECDEV_CALL_LOG=0` stops it everywhere.

## TUI viewer

```toml
[tui]
# ask y/n before `d` deletes a ^^^ remark
confirm_delete = true
# ask y/n before `q` or Esc quits
confirm_quit = true
# files pane width in columns (clamped to 20–60 and at most half the screen)
files_width = 32
# source line numbers beside blocks in the view (hidden under 60 columns)
gutter = true

[tui.palette]
# headings and group headers
heading = "#ffd75f"
# chrome, status bar, task ids
muted = "#9e9e9e"
frontmatter = "#87afaf"
code = "#d7afff"
checkbox_done = "#5fff87"
checkbox_open = "#ffaf00"
# ^^^ blocks (border and text)
remark = "#ff875f"
# &&& blocks (border and text)
answer = "#5fd7ff"
# cursor bar (black text on it) and focus border
selection = "#ffd75f"
# the comment modal
dialog = "#5fafff"
# pane borders
border = "#6c6c6c"
# stored-task status dots
task_draft = "#9e9e9e"
task_ready = "#5f87ff"
task_in_progress = "#ffd75f"
task_approval = "#ff5fd7"
task_blocked = "#ff5f5f"
# done and dropped dots are also dimmed
task_done = "#9e9e9e"
task_dropped = "#6c6c6c"
```

- `confirm_delete` and `confirm_quit` default to `true`. With them off, `d` deletes a remark and `q` or Esc quits without asking; `Ctrl-C` always quits at once.
- `files_width` (default `32`) fixes the files pane width in columns, clamped to 20–60 and to at most half the terminal. Rows too long for the pane end in `…`; the id and task icon stay visible. `b` hides or shows the pane, giving the view the full width.
- `gutter` (default `true`) shows each block's first source line number in a dim left gutter in the spec and stored-task views; the cursor block's number is highlighted. It hides when the view is narrower than 60 columns or with `gutter = false`. The stored task's header and timeline have no gutter.
- Every palette key takes a color name (`yellow`, `light red`, `dark gray`, ...) or `#rrggbb`. The file above lists all eighteen with their `default` theme values; copy only the keys you change, and unknown keys or colors fail at startup with the key named.
- On the cursor bar, the whole row is drawn in black on the `selection` color, so status dots and muted parts stay readable whatever the palette.
- The `default` theme uses saturated truecolor values, not the terminal theme's `light *` ANSI names, because those often render washed out.

### Themes

`specdev tui` ships four themes inside the binary: `default` (the saturated colors above), `light` (dark text for white or cream backgrounds), `high-contrast` (bright, clearly separated hues), and `calm` (low saturation for long sessions).

Open the theme picker with `Ctrl+P`, then "Switch theme". `↑`/`↓` or `j`/`k` preview each theme live, `Enter` keeps it and saves it, and `Esc` returns to the theme you had.

The pick is saved per user in `~/.specdev/tui.toml` (`$SPECDEV_HOME/tui.toml` when set), so it applies in every project:

```toml
theme = "light"
```

Without the file, the theme is `default`. An unknown or malformed file falls back to `default` with a warning in the status bar.

Layering: a key set in `[tui.palette]` in a project's `specdev.toml` wins over the theme, and the theme wins over `default`. Use `[tui.palette]` for per-project tweaks on top of any theme.

See [commands](commands.md#tui) for the viewer's keys. See the [agent configuration reference](../skills/specdev/references/config.md) for further explanation and configuration recipes. Server runtime settings are separate environment variables, documented in [server setup](server.md#settings).

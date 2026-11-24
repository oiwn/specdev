# Configuration

`specdev init` writes a commented `specdev.toml`. Every key is optional; missing values use built-in defaults. Unknown keys are rejected. Inside a limits section, omitted keys retain defaults and `0` disables a limit.

## Task contract

```toml
[task]
required_sections = ["Plan", "Acceptance"]
optional_sections = ["Summary", "Manual checks", "Context", "Findings", "Review", "Spec updates"]
extra_fields = []
explicit_only = true

[pipeline]
max_attempts = 3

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
confirm_delete = true   # ask y/n before `d` deletes a ^^^ remark
confirm_quit = true     # ask y/n before `q` or Esc quits

[tui.palette]
heading = "light yellow"
muted = "dark gray"           # chrome, status bar, group headers
frontmatter = "dark gray"
code = "light cyan"
checkbox_done = "light green"
checkbox_open = "light yellow"
remark = "light yellow"       # ^^^ blocks (border and text)
answer = "light cyan"         # &&& blocks (border and text)
selection = "light blue"      # border around the selected element
dialog = "light green"        # the comment modal
border = "gray"               # pane borders
```

- `confirm_delete` and `confirm_quit` default to `true`. With them off, `d` deletes a remark and `q` or Esc quits without asking; `Ctrl-C` always quits at once.
- Every palette key takes a color name (`yellow`, `light red`, `dark gray`, ...) or `#rrggbb`. The file above lists all eleven; copy only the keys you change, and unknown keys or colors fail at startup with the key named.
- The defaults are saturated truecolor values, not the terminal theme's `light *` ANSI names, because those often render washed out.

See [commands](commands.md#tui) for the viewer's keys. See the [agent configuration reference](../skills/specdev/references/config.md) for further explanation and configuration recipes. Server runtime settings are separate environment variables, documented in [server setup](server.md#settings).

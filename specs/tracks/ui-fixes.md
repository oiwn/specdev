# Track: UI fixes

## Goal

Make specdev's CLI output and TUI easy to read at a glance: grouped, aligned, color-coded where it helps, quiet where nothing is wrong. One unit per fix, small enough to do without a task file.

## State

- Units 1 (`skill check` output) and 2 (`skill install` output) are implemented and tested (2026-11-22, release 0.5.2). New UI fixes go here as new units.
- 2026-11-24: the operator looked at the `skill check` output and closed unit 1. The `run:` hint changes to `specdev skill update` with release-0-5-2 unit 7.
- 2026-11-29, first real use of stored tasks in the TUI (halalyx, task jcdd, cloud store). Fixed directly, awaiting the operator's look:
  - `c` on a picked list item put the `^^^` after the whole list; it now lands under the item, indented, as in a Markdown file (`Doc::insert_remark` runs on the fetched body; a changed target is refused on a conflict retry). The three remarks already in jcdd stay where the old code put them.
  - Every project's TUI shared one snapshot cache, `~/.specdev/cache/project.json`: `specdev tui` passes an empty root, which resolved to the fallback id `project`, so specdev's TUI showed halalyx's jcdd (and polled it, 404). `calllog::project` now resolves the empty root to the current directory. The server already filtered by project; only the local cache leaked.
- Open issues from the same run are the units below.

## Decisions

- **Colors:** raw ANSI, no new crate (as in `src/ws/progress.rs`). Only when stdout is a TTY and `NO_COLOR` is unset; piped output stays plain.
- **Palette:** green ok, yellow needs action, red wrong or unexpected, dim absent or hints, bold headers.
- **Quiet by default:** print detail only for what isn't fine.

## Units

### Stored-task writes feel instant

**Goal:** an edit in the TUI shows at once; the remote store's latency (300–1200 ms per call on the cloud) shows only as progress, never as a frozen view.

- **Now:** each write is a fetch plus a set plus a refetch (about 1.5–3 s on the cloud), the view updates only after it, and `saving…` blocks the next edit. Every 5 s the refresh costs three more calls (list, task, events), each 300–1300 ms.
- **Target:** apply the edit to the view at once and draw the changed text in gray (muted) while it is pending; the status bar shows the pending write (`saving 1…`) and its result. When the store confirms, the text turns normal; on a refusal it reverts and the bar shows why.
- **Queue, don't block:** further edits queue behind the pending one instead of being refused with `saving…`.
- **Cheaper refresh:** ask only for tasks changed since the last snapshot (the cache already tracks `since`), and fetch the open task's events only when its version moved.
- Moving the store to the Pi on the LAN (see the task-store switch task) cuts the latency itself; this unit is about not making the operator wait on it.

### Remark threads: Enter continues the thread

**Goal:** one key does the right thing on any remark thread, in Markdown files and stored tasks alike.

- **Now:** on a stored task `e` says "stored-task remarks are added with c" and `d` does nothing useful, so a misplaced or mistyped `^^^` can't be fixed (operator 2026-11-29: "unable to edit"; expected Enter to edit).
- **Rule (operator, 2026-11-29):** a target's `^^^`/`&&&` lines are a thread, and only its newest line is live. Your newest `^^^`, unanswered: Enter rewords it. An `&&&` is newest: Enter opens a follow-up `^^^` below it, because editing an answered remark rewrites the past. Older lines are read-only; an `&&&` is never edited.
- `c` adds a new remark; `d` deletes only your newest unanswered `^^^` (with the confirm from `[tui] confirm_delete`).
- Stored tasks write through the same versioned body write as `c`, reusing `Doc::replace_remark` and the delete path.

### Scroll margin around the selection

**Goal:** moving through a long list or document, you always see what comes next.

- **Now:** the selection reaches the top or bottom edge of the pane before the view scrolls, so the next item is hidden (operator, 2026-11-30: "on large bullet lists it's difficult to scroll").
- **Target:** like vim's `scrolloff`: the view scrolls early so that at least one whole item (block in block mode, list item in item mode), and at least 2 lines, stays visible beyond the selection in the direction of movement. Only at the very start or end of the document does the selection touch the edge. Same in Markdown files and stored tasks; paging (PgUp/PgDn) keeps the margin too.

### Remove `m` (advance) from the TUI

**Goal:** the TUI doesn't move tasks through the pipeline; the agent does.

- **Now:** `m` opens a confirm with `from → to` and calls the gated advance. The gates are written for the agent, so the operator gets an agent's instruction instead of an action: on halalyx task agje (in-progress/review, empty `## Review`), `m` answered "task needs a `## Review` with your review of the diff against Plan and scope before approval; add it before `specdev task advance <id> --to approval`" (2026-11-30).
- **Decision (operator, 2026-11-30):** remove `m`; the agent advances tasks. The operator's part stays as it is: remarks and ticks in the TUI, and approval or acceptance by confirming the agent's formal string, which the agent records.
- **Target:** drop the key, its confirm dialog and the `Advance` request from the TUI (`src/tui/app.rs`, `store_worker.rs`, `help.rs`, the hint lines, the behavior tests); the header still shows status, stage, and what the task waits for (for example "waits for the agent's review"). `specdev task advance` in the CLI is unchanged.

### Task list: slug and status dot

**Goal:** the left pane names a stored task in a few characters and shows its state at a glance.

- **Now:** the full title fills the pane, and the status comes after it in parentheses, so a long title hides it: in halalyx, done task agje reads `agje R1a: Spike: Toasty on Turso, FTS, ve` among 16 open tasks, unsorted (operator, 2026-11-30: "I don't see done tasks, where do they go?").
- **Order:** open tasks first, grouped by status (in-progress, approval, ready, blocked, draft), then done and dropped at the bottom under a dim `done` subheading, newest first.
- **Target:** `● <slug>`, with the dot colored by status: draft gray, ready blue, in-progress yellow (plus a dim stage letter: i, v, r, f), approval magenta, blocked red, done and dropped dim. The title and status line stay in the right pane's header. Needs the task slug (release-0-5-2, schema unit).

### skill check output

**Goal:** `specdev skill check` shows at a glance which skills are fine and which need action.

Target (plain form; colors per Decisions):

```
Global  ~/.agents/skills         not installed
Local   .agents/skills
  specdev      needs update      3 missing    run: specdev skill install --local
      references/examples.md   missing
      references/config.md     missing
      references/cli.md        missing
  decide       up to date        0.5.1
  code-health  up to date        0.5.1
  orchestrator not installed
  crew         not installed
  workspace    not installed
```

- Grouped by scope (Global, Local). A scope with nothing installed collapses to one line.
- One line per skill: name, overall state, short detail (installed-by version, or counts of missing/stale/modified files).
- Per-file lines only for files that aren't up to date.
- One install hint per scope when anything is missing or stale.
- Only the printing changes: reuse `check_skill_at`, `FileState`, `render_state` in `crates/cli/src/skill.rs`.

#### Findings

- `check()` now builds per-scope reports and renders them in one pass: empty scopes collapse, each skill gets one aligned line, drifted files get indented lines, and the install hint prints once per scope on the first skill needing action.
- Styling is raw ANSI behind `Palette::detect()` (`stdout().is_terminal()` and `NO_COLOR` unset): bold headers, green up to date, yellow needs action, red modified/newer/unknown, dim hints; otherwise plain.
- Kept `check_skill_at` and `FileState`, shortened `render_state` to concise per-file labels, and added `skill_check_plain_rendering`, which pins the exact target text.
- `cargo test -p specdev skill`: all 21 unit tests and all 3 e2e tests pass; `cargo clippy -p specdev --all-targets -- -D warnings` passes.
- Updated `skill_check_reports_states` in `crates/cli/tests/cli.rs` to the grouped format: collapsed empty scopes, version on a fresh install, `1 modified` / `1 stale` / `1 unknown` with per-file detail, and the local install hint.

#### Test report

- PASS nothing installed: both scopes collapse to one line (`Global  ~/.agents/skills         not installed`, `Local   .agents/skills           not installed`); piped through `cat` and with `NO_COLOR=1` there are 0 escapes; on a pty the labels/paths are bold and `not installed` is dim.
- PASS `skill install --local` then check: six aligned `up to date        0.5.1` rows; 0 escapes piped and with `NO_COLOR=1`; pty paints the states green; `NO_COLOR=1` on a pty is plain again (0 escapes).
- PASS deleted `references/config.md`: `specdev      needs update      1 missing    run: specdev skill install --local` plus one indented `references/config.md   missing`; plain/`NO_COLOR` output matches the target shape, pty shows the state and file in yellow.
- PASS hand-edited `SKILL.md`: `1 modified` with the same single hint and one indented `SKILL.md   modified`; that file line is red on a pty, plain/`NO_COLOR` stays escape-free.
- PASS hint once per scope: with `specdev` and `decide` both drifted, `run: specdev skill install --local` prints once; colors appear only on a TTY with `NO_COLOR` unset.
- Note: `script -q /dev/null` prepends its own `^D^H^H`; a control run (`script -q /dev/null echo hi`) shows the same, so it is harness noise, not specdev output.
- **PASS (operator, 2026-11-24):** "skill check looks as expected". Unit closed.

### skill install output

**Goal:** `specdev skill install` says what it did to each skill: installed, updated, or left as it was.

Today (operator 2026-11-22) every skill prints the same line whatever happened:

```
Installed specdev skill to .agents/skills/specdev
Installed decide skill to .agents/skills/decide
...
```

Target (plain form; colors per Decisions):

```
Local   .agents/skills
  specdev      updated           0.5.1 → 0.5.2   3 added, 1 changed
  decide       unchanged         0.5.2
  code-health  unchanged         0.5.2
  orchestrator installed         0.5.2
  crew         installed         0.5.2
  workspace    installed         0.5.2
```

- **States:**
  - `installed`: wasn't there;
  - `updated`: some files differed or were missing;
  - `unchanged`: every file already matched.
- **`updated` counts files** (added, changed). A hand-edited file that gets overwritten counts as `changed`.
- **Colors:** `installed` and `updated` green, `unchanged` dim.
- **Same layout as `skill check`:** reuse its scope header, aligned columns, and `Palette`.
- **Don't rewrite unchanged files,** so their mtime stays.

#### Findings

- `install` now installs each skill in report mode: it compares files before writing, skips identical ones (and the manifest when its stamp already matches), then renders one scope block with the same name/state columns and `Palette` as `skill check`.
- `InstallState` separates installed/updated/unchanged; `updated` shows `old → new` (old only when it differs) plus `N added, M changed`, with installed/updated green, unchanged dim, and plain output when piped or `NO_COLOR` is set.
- Added unit tests `skill_install_plain_rendering` (pins the target text), `install_reports_installed_updated_unchanged`, and `reinstall_leaves_unchanged_files_alone` (a read-only file proves it is not rewritten); e2e `skill_install_reports_changes` walks installed → unchanged → updated.
- `cargo test -p specdev skill` (24 unit + 4 e2e) and `cargo clippy -p specdev --all-targets -- -D warnings` pass.

#### Test report

- PASS fresh install (`target/stand/bin/specdev skill install --local` in a fresh `git init` scratch dir with `HOME` redirected): all six skills report `installed` in one `Local` block, exit 0. Piped through `cat` and with `NO_COLOR=1` piped there are 0 escapes; under `script -q /dev/null` the header is bold and every state green. Exact piped output:
  ```
  Local   .agents/skills
    specdev      installed         0.5.1
    decide       installed         0.5.1
    code-health  installed         0.5.1
    orchestrator installed         0.5.1
    crew         installed         0.5.1
    workspace    installed         0.5.1
  ```
- PASS second install: all six report `unchanged`, and `/usr/bin/stat -f '%Fm %N'` before/after is byte-identical for all 15 installed files (empty diff in all three runs), so no unchanged file is rewritten. 0 escapes piped and with `NO_COLOR=1`; pty renders `unchanged` dim. Exact piped output:
  ```
  Local   .agents/skills
    specdev      unchanged         0.5.1
    decide       unchanged         0.5.1
    code-health  unchanged         0.5.1
    orchestrator unchanged         0.5.1
    crew         unchanged         0.5.1
    workspace    unchanged         0.5.1
  ```
- PASS deleted `references/config.md` then install: `specdev` reports `updated` with `1 added`, the rest `unchanged`, exit 0; the file is restored. 0 escapes piped and with `NO_COLOR=1`; pty paints `updated` green. Exact piped output:
  ```
  Local   .agents/skills
    specdev      updated           0.5.1   1 added
    decide       unchanged         0.5.1
    code-health  unchanged         0.5.1
    orchestrator unchanged         0.5.1
    crew         unchanged         0.5.1
    workspace    unchanged         0.5.1
  ```
- PASS hand-edited `SKILL.md` then install: `specdev` reports `updated` with `1 changed`, the rest `unchanged`, exit 0, and the edit is overwritten. 0 escapes piped and with `NO_COLOR=1`; pty paints `updated` green. Exact piped output:
  ```
  Local   .agents/skills
    specdev      updated           0.5.1   1 changed
    decide       unchanged         0.5.1
    code-health  unchanged         0.5.1
    orchestrator unchanged         0.5.1
    crew         unchanged         0.5.1
    workspace    unchanged         0.5.1
  ```
- Note: the built binary is 0.5.1, so `updated` shows just `0.5.1` and no `old → new` arrow — correct per Findings, since the manifest version already equals the binary; the target's `0.5.1 → 0.5.2` only appears on a version change. `script -q /dev/null` prepends its own `^D^H^H` (harness noise, as in the unit above); representative pty bytes: `^[[32minstalled         ^[[0m`, `^[[2munchanged         ^[[0m`.

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --no-default-features
- [x] cargo test
- [x] cargo test --all-features
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check

## Learned

## Checkpoints

- 2026-11-22 — skill check groups by scope with one colored line per skill; skill install reports installed, updated, or unchanged and leaves unchanged files alone

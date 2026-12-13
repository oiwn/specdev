# Track: UI

## Goal

Make `specdev tui` and the CLI's text output easy to use at a glance for the operator: read, answer agents, tick what was checked, see what waits. What the TUI does and which keys do it is the spec `specs/tui.md`; this track holds the work to get there. One unit per fix, small enough for one package.

## State

- Built (2026-11-22 to 2026-11-30, details in `CHANGELOG.md`):
  - the TUI on tui-realm: files pane (tracks, tasks, specs) and view pane, block and item mode, remarks in Markdown files and stored tasks, help;
  - stored tasks: header with what the task waits for, timeline, Space ticks, `a` comments, remark threads (Enter continues, `d` deletes your unanswered remark), instant writes in gray with a queue and rollback, a cache that heals after a store switch;
  - the scroll margin (one item and at least 2 lines past the selection);
  - task rows `● <id> <slug>`, the dot colored by status, open tasks grouped by status, done and dropped under a dim `done` heading;
  - no pipeline moves in the TUI (`m` removed);
  - CLI: `skill check`, `skill install` and `skill update` reports; `service health` naming the store and the decider.
- Operator, 2026-11-30: "the whole TUI is already usable"; polish continues in the release's polish window.
- Merged 2026-11-30 from `ui-fixes` (finished units dropped), the TUI bugs of `release-bugs`, and draft task 0045 (TUI milestone 2): its search and dashboard are units below; its frontmatter rendering is obsolete (stored tasks have no frontmatter) and its task-actions modal is dropped by the no-pipeline-moves decision.

## Decisions

- **The TUI is the operator's surface, agents do the pipeline** (operator, 2026-11-30): no approve, advance, block, drop or done from the TUI; acceptance is the operator's words, recorded by the agent.
- **Remark threads:** only the newest line of a thread is live; an answered remark is history (operator, 2026-11-29).
- **Task rows show the id and the slug** (operator, 2026-11-30): tasks are referred to by id; the slug says what it is.
- **CLI colors:** raw ANSI or `anstyle`/`anstream` (already in the build through clap), only on a terminal with `NO_COLOR` unset; piped output stays plain for agents. Palette: green ok, yellow needs action, red wrong, dim absent or hints, bold headers.
- **Quiet by default:** print detail only for what isn't fine.

## Units

### Operator checks (current)

- [ ] the scroll margin on a long list
- [ ] a real project's task list once its tasks have slugs (`● <id> <slug>`, colors, the `done` group)
- [ ] remarks on `specs/tui.md` (the draft spec and its open questions)

### Right padding for every remark kind (from release-bugs)

- **Now:** only `^^^` remarks on list items get right-hand padding; remarks after a paragraph, a heading or a top-level line, and `&&&` answers don't (operator, 2026-11-25).
- **Target:** every remark block padded the same way; a render test per position (item, paragraph, top level, answer).

### A key that jumps to tasks

- `r` and `s` jump to tracks and specs; tasks are reached only with `[`/`]`. Add `t`, and list it in help and `specs/tui.md`.

### The `done` group stays short

- Depends on the operator's answer in `specs/tui.md` (cap at the last N with a count of the rest, or fold it with a key).

### Readable timeline (operator 2026-12-13)

- Stored task `readable-timeline`: events say what changed ("ticked Acceptance 2", "remark on Plan 3", "edited Plan (+6 −2 lines)") instead of a bare `set:`; runs fold; same wording in `task log`.

### Search (from 0045)

- **Files pane:** `/` filters the list as you type, fzf-style (letters in order, case-insensitive) over id, slug and title; rank by consecutive letters, word starts, then shorter labels.
- **View:** `/` searches the rendered text of the open file or task, matches highlighted, `n`/`N` next and previous, Esc clears; `→` selects the block holding the match.

### Later

- **Dashboard (from 0045):** one view of what waits for the operator: tasks in approval or blocked, open remarks per file, tracks with their current unit; across projects once the store makes that cheap.
- **Add a task from the TUI** (`specs/ideas.md`, 2026-11-30).
- **Multi-line remarks:** `ctrl+j` for a new line, bullets (`specs/ideas.md`, comments editor; `ratatui-textarea` is the candidate, `specs/roadmap.md`).
- **Colored CLI output** for `status`, `check`, `task list`, `task show` (`specs/ideas.md`, with the library choice).

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo test --workspace
- [ ] cargo clippy --all-targets --all-features -- -D warnings
- [ ] specdev check
- [ ] the operator tries each unit live in `specdev tui`

## Learned

- Behavior tests render to a fixed-size test backend, so visible rows, colors and the status bar can be asserted; the TUI units ship with them.
- Text agents parse must not change with colors: test with the output piped and with `NO_COLOR=1`.

## Checkpoints

- 2026-11-22 — skill check groups by scope with one colored line per skill; skill install reports installed, updated, or unchanged and leaves unchanged files alone

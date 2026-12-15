# TUI: `specdev tui`

The operator's window into a project: read specs, tracks and stored tasks; answer agents with remarks; tick what you checked. Agents do the rest (state changes, prose, commits). Draft 2026-11-30, written from the key bindings as built; gaps are listed at the end.

## Layout

- **Files pane** (left): three groups, `tracks`, `tasks`, `specs`. Moving the cursor previews the entry at once.
- **Task rows:** `● <id> <slug>`. The dot's color is the status: draft gray, ready blue, in-progress yellow (with a dim stage letter: i, v, r, f), approval magenta, blocked red. Open tasks come first, grouped by status, newest first; done and dropped tasks sit under a foldable `done` row.
- **Folders:** specs in subfolders of `specs/` sit under fold rows (`▸ research  12` folded with its file count, `▾ research` open); files inside show their stem, indented by depth. Top-level files come first, then folders. Folders and `done` start folded; the folder holding the cursor's file opens. Fold state lasts for the session.
- **View pane** (right): the selected file or task as blocks (headings, paragraphs, lists, code). A stored task adds a header (title; `id · slug · status · kind · priority · version`; what it waits for; Plan and Acceptance progress) and a timeline at the end (the last few events, older ones counted). Timeline lines say what changed in words: `ticked Acceptance 2 "cargo test passes"`, `remark on Plan 3`, `edited Plan, Review (+7 −2 lines)`, `set priority p2 → p1`; runs of the same actor and kind fold into one line (`operator 3 remarks on Plan`), and the operator's own ticks and remarks are dimmed. `specdev task log` uses the same wording.
- **Status bar:** the hint line for the current mode, then notices: `saving N…`, `saved`, a refusal, `stale` when the store is unreachable.
- **Help:** `?`.

## User stories

Every interaction, navigation included, is written up as a story in `specs/stories.md`.

## Keys

**Anywhere**
- `?`: help. `q`: quit (asks; `[tui] confirm_quit`). Ctrl-C: quit at once.
- `Tab`: switch between the files and the view pane.
- `PgUp`/`PgDn`: page the focused pane.
- Ctrl+P (files pane or view, not in the composer or a popup): command palette. Type to filter, `↑`/`↓` or Ctrl-N/Ctrl-P move, Enter runs, Esc closes. Entries:
  - "Switch theme": the theme picker. `↑`/`↓` or `j`/`k` preview live, Enter keeps and saves it to `~/.specdev/tui.toml`, Esc restores the previous theme. `[tui.palette]` keys override the chosen theme.
  - "Statistics": specs, tracks, stored tasks, and recent activity for the project; "store offline" without a task list.

**Files pane**
- `↑`/`↓` or `j`/`k`: move; the view previews the entry.
- `[` / `]`: previous / next group; `r` / `t` / `s`: jump to tracks / tasks / specs.
- `→`, `l`, Enter or `g`: focus the view.
- On a stored draft: `a` approves it (asks y/n), as in the view.
- On a done or dropped task: `d` deletes it from the store with its events and links (asks y/n; `[tui] confirm_delete`). Open tasks are refused with a notice. The CLI has no delete command (open question in `specs/ctx.md`).
- On a fold row (a folder or `done`): Enter, `→`, `l` or Space opens or closes it; `←`/`h` closes it. `←`/`h` on a file inside a folder moves to the folder's row.

**View, block mode**
- `↑`/`↓` or `j`/`k`: move block by block; the view keeps one item of margin above and below the selection.
- `→`, `l` or `>`: step into the list under the cursor (item mode).
- `←`, `h` or `<`: back to the files pane.
- `c`: add a remark to the block. Enter or `e`: continue the block's thread. `d`: delete your newest unanswered remark.
- Stored draft: `a` approves it (asks y/n; the popup says what approving does). The TUI writes no timeline comments (operator, 2026-12-15): a note on the task is a `^^^` remark in the task itself (`c`).

**View, item mode**
- `↑`/`↓`: move item by item. `←`, `h`, `<` or Esc: leave the list.
- `c`, Enter, `e`, `d`: as in block mode, on the picked item.
- Stored task: Space ticks or unticks the item's checkbox.

**Composer**
- Type the remark; Enter saves; an empty Enter cancels; Esc keeps the text as a draft that reopens on the same target.

**Confirm dialogs**
- `y`: yes; `n` or Esc: no (Enter does nothing, so a stray Enter never deletes or quits).

## Rules

- **Threads:** a target's remarks and the agent's answers form a thread; only the newest line is live. Your unanswered remark can be reworded or deleted; once answered it is history, and Enter adds a follow-up instead. Answers are never edited from the TUI.
- **Read-only places:** frontmatter, specdev-written sections, code blocks, and marker lines themselves (a remark attaches to content); the notice says which.
- **Writes to stored tasks** go through the server with the task's version. They show at once, queue behind each other, and roll back with a message on a refusal. A conflict with someone else's edit reloads the task from the store.
- **Approval is the only pipeline step:** `a` approves a draft, refused while it has an unanswered `^^^`, when it isn't a draft, or when it is already approved. Approval is a flag, not text, and goes to the store at the version on screen; a conflict is not retried, since the operator approved what they read. The TUI never advances, blocks, drops or closes a task; agents do, after the operator says so.

## Not yet

- **Add a task** from the tasks pane (`specs/ideas.md`, 2026-11-30).
- **Search** across tasks and files.
- **Multi-line remarks** (`ctrl+j` for a new line, bullets; `specs/ideas.md`, comments editor).
- **A dashboard** of what waits for the operator across projects.

## Open questions

- Should Space also tick checkboxes in Markdown files, or stay stored-task only?
- Should accepting a result have a TUI step after all (the operator presses a key, the agent is told), or stay words-only?

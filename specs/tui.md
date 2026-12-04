# TUI: `specdev tui`

The operator's window into a project: read specs, tracks and stored tasks; answer agents with remarks; tick what you checked. Agents do the rest (state changes, prose, commits). Draft 2026-11-30, written from the key bindings as built; gaps are listed at the end.

## Layout

- **Files pane** (left): three groups, `tracks`, `tasks`, `specs`. Moving the cursor previews the entry at once.
- **Task rows:** `● <id> <slug>`. The dot's color is the status: draft gray, ready blue, in-progress yellow (with a dim stage letter: i, v, r, f), approval magenta, blocked red. Open tasks come first, grouped by status, newest first; done and dropped tasks sit under a foldable `done` row.
- **Folders:** specs in subfolders of `specs/` sit under fold rows (`▸ research  12` folded with its file count, `▾ research` open); files inside show their stem, indented by depth. Top-level files come first, then folders. Folders and `done` start folded; the folder holding the cursor's file opens. Fold state lasts for the session.
- **View pane** (right): the selected file or task as blocks (headings, paragraphs, lists, code). A stored task adds a header (title; `id · slug · status · kind · priority · version`; what it waits for; Plan and Acceptance progress) and a timeline at the end (the last few events, older ones counted).
- **Status bar:** the hint line for the current mode, then notices: `saving N…`, `saved`, a refusal, `stale` when the store is unreachable.
- **Help:** `?`.

## User stories

1. **See where things stand.** Open `specdev tui` in the project. Tasks waiting for you are magenta (approval); blocked ones are red. Select a task to read its header: the "waits for" line says whose move it is.
2. **Review a draft.** Select the draft, `Tab` to the view, walk the Plan with `↓`/`↑`, step into a list with `→` to pick single items. On anything you disagree with, `c` and type a remark; Enter saves it under the item. When everything reads right and your remarks are answered, press `A`, then `y`. The header turns to "approved: waits for the agent"; the agent compresses the dialogue and starts. No approval text is typed or quoted: the body is the record.
3. **Continue a conversation.** On an item whose last line is the agent's `&&&` answer, press Enter: the composer opens for a follow-up remark below the answer. On your own unanswered remark, Enter rewords it; `d` deletes it.
4. **Tick what you checked.** On a stored task, pick a checkbox item (for example a Manual check you looked at) and press Space. The tick shows at once in gray, then turns normal when the store confirms.
5. **Leave a note on the task, not on a line.** `a` opens a timeline comment on the open stored task.
6. **Accept a result.** The task is magenta with "waits for your acceptance". Read the Summary and the timeline, then tell the agent you accept; it runs `task done`. The TUI doesn't close tasks itself.
7. **Read a spec or track.** `r` jumps to tracks, `s` to specs, `[` and `]` step between groups. Remarks work the same on Markdown files: they are written straight into the file.
8. **Keep going when the store is slow or down.** Edits queue and show as pending; a refusal rolls the edit back and says why. With the store down, the list shows `stale` and editing keys answer "offline: read only".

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
- On a stored draft: `A` approves it (asks y/n), as in the view.
- On a fold row (a folder or `done`): Enter, `→`, `l` or Space opens or closes it; `←`/`h` closes it. `←`/`h` on a file inside a folder moves to the folder's row.

**View, block mode**
- `↑`/`↓` or `j`/`k`: move block by block; the view keeps one item of margin above and below the selection.
- `→`, `l` or `>`: step into the list under the cursor (item mode).
- `←`, `h` or `<`: back to the files pane.
- `c`: add a remark to the block. Enter or `e`: continue the block's thread. `d`: delete your newest unanswered remark.
- Stored task: `a` adds a timeline comment. Stored draft: `A` approves it (asks y/n).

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
- **Approval is the only pipeline step:** `A` approves a draft, refused while it has an unanswered `^^^`, when it isn't a draft, or when it is already approved. Approval is a flag, not text, and goes to the store at the version on screen; a conflict is not retried, since the operator approved what they read. The TUI never advances, blocks, drops or closes a task; agents do, after the operator says so.

## Not yet

- **Add a task** from the tasks pane (`specs/ideas.md`, 2026-11-30).
- **A key that jumps to tasks**, like `r` and `s`; today only `[`/`]` reach the group.
- **Search** across tasks and files.
- **Multi-line remarks** (`ctrl+j` for a new line, bullets; `specs/ideas.md`, comments editor).
- **A dashboard** of what waits for the operator across projects.

## Open questions

- Should Space also tick checkboxes in Markdown files, or stay stored-task only?
- Should accepting a result have a TUI step after all (the operator presses a key, the agent is told), or stay words-only?

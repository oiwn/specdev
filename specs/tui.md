# TUI: `specdev tui`

The operator's window into a project: read specs, tracks and stored tasks; answer agents with remarks; tick what you checked. Agents do the rest (state changes, prose, commits). Draft 2026-11-30, written from the key bindings as built; gaps are listed at the end.

## Layout

- **Files pane** (left): three groups, `tracks`, `tasks`, `specs`. Moving the cursor previews the entry at once. Its width is fixed by `[tui] files_width` (default 32 columns, clamped to 20–60 and to at most half the terminal), so long titles never widen it; rows too long end in `…`, keeping the task icon and id visible. `b` hides or shows the pane, giving the view the full width.
- **Task rows:** `<icon> <id> <slug>`, one icon for the whole state: `?` draft, `◉` approved draft, `▪` ready, `∆` `⊤` `◊` `↩` for implement, verify, review and fix, `!` approval, `⊘` blocked, `✓` done, `⊗` dropped. The icon wears the status color: draft gray, approved draft green, ready blue, in-progress yellow, approval magenta, blocked red, done and dropped gray and dim. Every icon is one character one cell wide (no emoji, nothing East Asian wide or ambiguous); the table is `ICONS` in `src/tui/theme.rs`. Open tasks come first, grouped by status, newest first; done and dropped tasks sit under a foldable `done` row.
- **Folders:** specs in subfolders of `specs/` sit under fold rows (`▸ research  12` folded with its file count, `▾ research` open); files inside show their stem, indented by depth. Top-level files come first, then folders. Folders and `done` start folded; the folder holding the cursor's file opens. Fold state lasts for the session.
- **View pane** (right): the selected file or task as blocks (headings, paragraphs, lists, code). A dim left gutter shows each block's first source line number, sized to the widest number and highlighted on the cursor block; it hides when the view is narrower than 60 columns or `[tui] gutter = false`. A stored task adds a header (the creation time in local time and its age, such as `2026-12-16 14:05 · 3d ago`, lead the first line before the title; then `<icon> id · slug · status · kind · priority · version`, the words after the row's icon; what it waits for; Plan and Acceptance progress) and a timeline at the end (the last few events, older ones counted); the gutter covers the task body only. When the title would push the creation time off the line it ends in `…`, keeping the date and age. Timeline lines say what changed in words: `ticked Acceptance 2 "cargo test passes"`, `remark on Plan 3`, `edited Plan, Review (+7 −2 lines)`, `set priority p2 → p1`; runs of the same actor and kind fold into one line (`operator 3 remarks on Plan`), and the operator's own ticks and remarks are dimmed. `specdev task log` uses the same wording.
- **Mail screen:** Tab switches the whole TUI between the work screen (files and view) and the mail screen; Shift-Tab does the same. Each screen keeps its own cursor, scroll and folds. The mail screen is read-only: it reads through the watch routes as the caller `tui` (so its reads appear in the call log under that name), never marks anything seen, and changes no state. A stats line at the top shows `N threads · N open · N closed · N messages · last 5m ago` from the thread list, or `no mail yet` when the project has none. Its left pane lists every thread newest activity first as `<time>  <sender>  <subject>`, adding `(<n>)` only when the thread has more than one message; the time is the last message's as `01:43` today and `Dec 15 01:43` on another day, and the sender leaves out the project's own `@slug` and `orch`. Closed threads sit under a folded `closed` row like `done` tasks. Its right pane's border names the selected thread's subject and state (`<subject> · open` or `closed`), and inside it each message is oldest first with a bold `<sender> · <kind> · <date time>` header, the kind colored by `Theme::message_kind_style`, followed by its body as Markdown in the same view styles, wrapped at 100 columns with a 2-column margin and a blank line plus a dim rule between messages. The thread list updates about every 5 s; a new report or question shows a notice such as `mail: report from worker-2: nbx4 done` in the status bar on either screen. A failed poll shows its reason in plain words on the mail screen and as a notice — `mail: server refused: …` for a refusal, `mail: server is unreachable; …` for a down server, or `mail: server is too old (no such route); …` for a server without the watch routes — while the title and status bar show `stale` and the last threads stay.
- **Status bar:** the active screen and switch hint (`work · Tab: mail` or `mail · Tab: work`), then the hint line for the current mode and notices: `saving N…`, `saved`, a refusal, `stale` when the store or mail list is unreachable.
- **Help:** `?`. **Legend** of the task icons: `L`.

## User stories

Every interaction, navigation included, is written up as a story in `specs/stories.md`.

## Keys

**Anywhere**
- `?`: help. `L`: the legend of the task icons (any key closes it). `q`: quit (asks; `[tui] confirm_quit`). Ctrl-C: quit at once.
- `Tab` / Shift-Tab: switch between the work screen and the mail screen, from anywhere except an open popup or the composer (Tab keeps its editing meaning there).
- `b`: hide or show the files pane on the work screen; when it hides, the focus moves to the view and the view takes the full width. Any focus request back to the files pane shows it again.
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

**Mail screen**
- Left (thread list): `↑`/`↓` or `j`/`k` move between threads and the `closed` fold row; `PgUp`/`PgDn` page. Enter, `→`, `l` or Space opens or closes the `closed` fold row; on a thread `→`, `l` or Enter moves to the right pane. `←`/`h` closes an open fold or returns from a closed thread to the fold row.
- Right (thread): `↑`/`↓` or `j`/`k` scroll the messages; `PgUp`/`PgDn` page. `←`, `h`, `<` or Esc returns to the thread list.

**Composer**
- Type the remark; Enter saves; an empty Enter cancels; Esc keeps the text as a draft that reopens on the same target.

**Confirm dialogs**
- `y`: yes; `n` or Esc: no (Enter does nothing, so a stray Enter never deletes or quits).

## Rules

- **Threads:** a target's remarks and the agent's answers form a thread; only the newest line is live. Your unanswered remark can be reworded or deleted; once answered it is history, and Enter adds a follow-up instead. Answers are never edited from the TUI.
- **Read-only places:** frontmatter, specdev-written sections, code blocks, and marker lines themselves (a remark attaches to content); the notice says which.
- **Mail is watch-only:** the mail screen lists every thread and reads messages through the server's read-only routes; it marks nothing seen, and has no reply or close.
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

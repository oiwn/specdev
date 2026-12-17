# TUI stories: every interaction in `specdev tui`

What the operator can do in the TUI, written as stories: the situation, the keys, what happens. Layout, the key reference and the rules live in `specs/tui.md`; this file is the walk-through. Keep it in step with the key handlers (`src/tui/files.rs`, `src/tui/view.rs`, `src/tui/mail.rs`, `src/tui/app.rs`) and the help popup (`src/tui/help.rs`): a new key gets a story here. Stories marked **planned** aren't built yet.

## 0. Task workflow: when it's my move

Two different things are both called "approval", and that's what makes it confusing:

- **Approve the plan** (draft approval): the `approved` mark on a draft (the green `◉` in the task list, `draft · approved` in its header), set with `a` in the TUI or `specdev task approve <id>`. Without it no agent can move the draft to `ready`. It covers the body I read; open `^^^` remarks block it.
- **Accept the result** (the `approval` status, magenta): the agent has finished implement, verify and review. I run the Manual checks and say yes; the agent runs `task done`, which refuses while a Manual check is unticked.

Everything else is the agent's move. The task header's "waits for" line says whose move it is.

1. **No task at all.** A small fix, a spec edit, a `^^^` remark: the agent just does it, without a task and without an approval. Nothing waits on me except reading the diff.
2. **An agent drafts a task.** It appears with a gray `?` (`draft`) and waits for me. I read the Plan, scope and Acceptance, and leave `^^^` remarks; the agent answers with `&&&` and edits. When I'm happy: `a`, `y`. The row's icon turns `◉` (green) and the header reads `draft · approved`.
3. **Approved, but still a draft.** `◉` (`draft · approved` in the header) is the agent's move, not mine: it compresses the resolved remarks into the plan and advances the task to `ready` (blue `▪`). If it sits there, tell the agent to pick it up.
4. **The agent builds it.** `ready → in progress`: implement, then verify (Acceptance boxes ticked with evidence), then review (`## Review` written), each stage with its own yellow icon. A failed verify or requested changes loop through `fix`. I'm not involved; I can read the timeline.
5. **The result waits for me.** The task turns magenta (`!`), "waits for your acceptance". I read the Summary and the Review, run the Manual checks and tick them (Space), then tell the agent to finish; `task done` closes the task and the Summary goes into `CHANGELOG.md`. If something's wrong, I say so and the agent moves the task back to fix.
6. **Stuck or not wanted.** A blocked task is red (`⊘`) and says why; it goes back once the blocker is gone. A task nobody wants is dropped (`⊗`). Done (`✓`) and dropped tasks can be deleted with `d` (section 6).
7. **Several at once** (**planned**, task kql5). Several tasks can be in progress; starting one makes the agent its owner, and a start whose files overlap another in-progress task is refused unless the agent gives a reason. Each task still has the same two approvals of mine.

## 1. Start and orient

1. **Open the project.** Run `specdev tui` in the project. The files pane (left) lists `tracks`, `tasks` and `specs`; the view (right) previews the entry under the cursor; the status bar at the bottom shows which screen is active and that Tab switches (`work · Tab: mail`), the hint line for the current mode and any notice.
2. **See where things stand.** Task rows read `<icon> <id> <slug>`: one icon for the whole state, no status word and no stage letter. `?` is a draft, `◉` an approved draft, `▪` ready, `∆` `⊤` `◊` `↩` implement, verify, review and fix, `!` approval, `⊘` blocked, `✓` done and `⊗` dropped; the color is the status (draft gray, approved draft green, ready blue, in progress yellow, approval magenta, blocked red, done and dropped dim). Open tasks come first, done and dropped ones sit under the folded `done` row. Select a task: its header repeats the icon before the words (`∆ k7f3 · slug · in-progress/implement · …`), and its "waits for" line says whose move it is.
3. **Get help.** `?` opens the help popup with every key; any key closes it and does nothing else.
4. **Read an icon.** `L` (Shift-l) opens the legend: every icon in its color with its meaning, one per line, as `!  approval · waits for your acceptance`. Any key closes it and does nothing else. It opens from the files pane and from the view; plain `l` is not the legend, it moves to the view or into a list.
5. **Quit.** `q` asks y/n (skipped with `[tui] confirm_quit = false`); `Esc` in the files pane asks too. Ctrl-C or Ctrl-D quits at once, from anywhere, even through an open prompt.
6. **Work with the store down.** The task list shows `stale` and keeps the last list it had; the mail screen shows `stale` the same way and keeps its last threads; editing keys on stored tasks answer "offline: read only". Markdown files stay editable.

## 2. Navigate the files pane

1. **Move through entries.** `↓`/`↑` or `j`/`k` move the cursor; the view previews the entry at once, no Enter needed. `PgDn`/`PgUp` page the list.
2. **Jump to a group.** `t` jumps to tasks, `r` to tracks, `s` to specs. `]` and `[` step to the next and previous group.
3. **Open a folder.** Specs in subfolders sit under fold rows (`▸ research  12`). On a fold row, Enter, `→`, `l` or Space opens it; the same keys or `←`/`h` close it. On a file inside a folder, `←`/`h` moves up to the folder's row. Folders start folded, except the one holding the cursor's file; fold state lasts for the session.
4. **See closed tasks.** The `done` row is a fold like a folder: open it to list done and dropped tasks.
5. **Go to the view.** On a file or task, `→`, `l`, Enter or `g` focuses the view; `←` or `h` goes back to the files pane. `Tab` switches screens, not panes.
6. **Act on the view from the files pane.** `c` and `e` focus the view and act on its cursor target, as if pressed there (add a remark, continue the thread). On a stored draft, `a` approves it (asks y/n).
7. **Hide the files pane.** `b` hides the files pane and moves the focus to the view, which takes the full width; `b` again brings the pane back and the focus stays in the view. `[tui] files_width` fixes the pane width (default 32 columns, clamped to 20–60 and at most half the terminal), so long titles end in `…` instead of widening it; the task icon and id stay visible.

## 3. Read in the view

1. **Walk a document.** `↓`/`↑` or `j`/`k` move block by block (headings, paragraphs, lists, code); the view keeps one item of margin above and below. `PgDn`/`PgUp` page.
2. **Pick a single list item.** On a list, `→`, `l` or `>` steps into it (item mode); `↓`/`↑` move item by item. `←`, `h`, `<` or Esc leave the list back to block mode.
3. **Go back to the files.** In block mode, `←`, `h` or `<` returns to the files pane.
4. **Read a stored task.** The view adds a header (the title; the row's icon, then id, slug, status, kind, priority and version in words; what it waits for; Plan and Acceptance progress) and a timeline at the end with the latest events, older ones counted.
5. **Read the line numbers.** Each block shows its first source line number in a dim left gutter, sized to the widest number; the cursor block's number is highlighted. It hides when the view is narrower than 60 columns or with `[tui] gutter = false`. A stored task shows the gutter for its body only: no numbers beside the header, wait line or timeline. Remarks and the composer still target the same source lines.

## 4. Remarks

1. **Disagree with a line.** On a block or a picked item, `c` opens the composer; type and press Enter to save a `^^^` remark under the target. In a Markdown file it is written straight into the file; on a stored task it goes to the store.
2. **Continue a conversation.** On a target whose last line is the agent's `&&&` answer, Enter or `e` opens the composer for a follow-up below the answer. With no remark there yet, Enter or `e` adds one.
3. **Reword my remark.** On my own unanswered remark, Enter or `e` opens it in the composer to reword.
4. **Delete my remark.** `d` deletes the newest unanswered remark on the target, after y/n (skipped with `[tui] confirm_delete = false`). Answered remarks stay ("answered remarks stay; add a follow-up, or let the agent compress the dialogue"). On a list whose items carry the remarks, the notice says to pick the item with `→` first.
5. **Use the composer.** Type the remark; Ctrl-W, Ctrl-U, Ctrl-A and Ctrl-E edit as in a shell. Enter saves; Enter on an empty line cancels; Esc keeps the text as a draft that reopens on the same target.
6. **Hit a read-only place.** Frontmatter, specdev-written sections, code blocks and marker lines take no remarks; the notice says which.

## 5. Stored tasks

1. **Review a draft.** Select the draft, go to the view, walk the Plan, step into lists to pick items, `c` on anything I disagree with. When everything reads right and my remarks are answered, `a`, then `y` (the popup says what approving does): a notice confirms it, the header reads `draft · approved`, and the task's icon changes from the gray `?` to a green `◉`. `a` is refused while an unanswered `^^^` is left, when the task isn't a draft, or when it is already approved.
2. **Tick what I checked.** In item mode on a checkbox item (say, a Manual check), Space ticks or unticks it. The tick shows at once in gray and turns normal when the store confirms.
3. **Leave a note on the task.** `c` on the line it concerns (the title or Summary for the task as a whole) leaves a `^^^` remark in the task itself; the TUI writes no timeline comments.
4. **Accept a result.** The task is magenta with a `!` and "waits for your acceptance". Read the Summary and the timeline, then tell the agent; it runs `task done`. The TUI doesn't close tasks.
5. **Read what happened.** The timeline under the body says who did what, in words: `orch edited Plan (+6 −2 lines)`, `operator ticked Acceptance 2 "cargo test passes"`, `set priority p2 → p1`. A run of my own remarks folds into one dimmed line (`operator 3 remarks on Plan`), so the agent's moves stand out. `specdev task log <id>` prints the same lines.
6. **Edit while the store is slow.** Edits show at once, queue behind each other (`saving N…`, then `saved`), and roll back with the reason on a refusal. A conflict with someone else's edit reloads the task.
7. **See when a task was created.** The view's first line starts with the task's creation time in local time and its age, dimmed, such as `2026-12-16 14:05 · 3d ago` (or `just now`, `5h ago`), before the title. If the pane is too narrow the title ends in `…` and the date and age stay; the timeline keeps its own event times.

## 6. Delete a closed task

1. **Clear out a closed task.** Open the `done` fold, select a done or dropped task, press `d`. The popup asks "Delete task <id> <slug>?" with the title and a warning that the timeline and links go too (`y` in red); `y` removes the task with its events and links from the store and the row disappears; `n` or Esc keeps it. With `[tui] confirm_delete = false` it goes at once.
2. **Try it on an open task.** `d` on an open task shows "only done or dropped tasks can be deleted" and opens no popup.

## 7. Command palette

1. **Find a command.** Ctrl+P in the files pane or the view (not in the composer or a popup) opens the palette. Type to filter; `↑`/`↓` or Ctrl-N/Ctrl-P move; Enter runs; Esc closes.
2. **Switch theme.** "Switch theme" opens the picker: `↑`/`↓` or `j`/`k` preview themes live, Enter keeps one and saves it to `~/.specdev/tui.toml`, Esc restores the previous theme. `[tui.palette]` keys override the chosen theme.
3. **See statistics.** "Statistics" shows specs, tracks, stored tasks and recent activity for the project; without a task list it says "store offline". Esc closes it.

## 8. Confirm dialogs

1. **Answer a prompt.** Quit, delete and approve ask y/n in a popup. `y` goes ahead; `n` or Esc backs out. Enter does nothing, so a stray Enter never deletes, approves or quits. While the popup is open, only its keys count: the cursor under it stays put.

## 9. Watch the mail

1. **Switch screens.** `Tab` (or Shift-Tab) switches the whole TUI between the work screen and the mail screen, from anywhere except an open popup or the composer; inside the composer Tab keeps its editing meaning. Each screen keeps its own cursor, scroll and folds, so switching back lands where I left. The status bar says `mail · Tab: work` while the mail screen is active.
2. **See every thread.** The mail screen's top line shows the project's mail stats from the thread list: `N threads · N open · N closed · N messages · last 5m ago`, or `no mail yet` when there are none. The left pane lists every thread of the project newest activity first as `<time>  <sender>  <subject>`, with `(<n>)` only when the thread has more than one message: the last message's time (`01:43` today, `Dec 15 01:43` on another day), the sender without the project's own `@slug` and without `orch`, then the subject. Closed threads sit under the folded `closed` row; Enter, `→`, `l` or Space opens and closes it, and `←`/`h` closes it or steps back to the fold row. `↑`/`↓` or `j`/`k` move and `PgUp`/`PgDn` page; `→`, `l` or Enter on a thread moves into its messages.
3. **Read a thread.** The right pane's border shows the thread's subject and state (`<subject> · open` or `closed`). Inside, each message is oldest first with a bold `<sender> · <kind> · <date time>` header, the kind in its own color, and its Markdown body wrapped at 100 columns with a 2-column margin, using the same Markdown view as the work screen; a blank line and a dim rule separate messages. Reports and questions stand out by the kind's color. `↑`/`↓` or `j`/`k` and `PgUp`/`PgDn` scroll the messages; `←`, `h` or Esc returns to the thread list.
4. **Watch new mail.** The TUI polls every few seconds. When a report or question arrives, a notice such as `mail: report from worker-2: nbx4 done` appears in the status bar on either screen, and the new message shows in its thread. Nothing here is marked seen: `specdev msg inbox --as orch` reports the same unseen messages as before.
5. **Stay watch-only.** The mail screen reads as the caller `tui`, and reading a thread changes no state: no seen cursor moves and `tui` gets no inbox state; there is no reply and no close from the TUI, now or later. When a poll fails the top of the mail screen and the status bar say why in plain words — `mail: server refused: …`, `mail: server is unreachable; …`, or `mail: server is too old (no such route); …` — while the title and status bar say `stale` and the last thread list stays on screen.

## Not yet

- **Add a task** from the tasks group (`specs/ideas.md`, 2026-11-30).
- **Search** across tasks and files.
- **Multi-line remarks** (`ctrl+j` for a new line, bullets; `specs/ideas.md`, comments editor).
- **A dashboard** of what waits for the operator across projects.
- **Space ticks in Markdown files**: open question in `specs/tui.md`.

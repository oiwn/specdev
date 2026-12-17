---
name: specdev
description: >
  Use when working in a project that uses specification-driven development. Start from specs/overview.md and specs/ctx.md, treat specs as the active context, keep ctx.md concise and decision-relevant, route content to its right home (changelog/roadmap/ideas/overview), address user remarks marked with ^^^ and answer with &&&. Drive stored tasks through the specdev CLI (task new/edit/tick/advance/scope/done, check), and work tracks in specs/tracks/ unit by unit with checkpoints. Trigger when the user asks to work on specs, continue from specs, pick up or create a task or track, address remarks, compress specs, or when entering a project with a specs/ directory.
---

Teaches the agent to work with project specs as the primary planning, coordination, and memory surface. Specs are Markdown files in a `specs/` directory. Tasks no longer live in files: they live in SurrealDB, reached through `specdev task`. The CLI owns task fields, state, scope, and history; the agent owns body prose through `task edit` and `tick`.

## Invariants

Hold these at all times. They exist because agents silently drift on exactly these points.

- **Task identity is immutable by default.** The stored task's title and the `ctx.md` title name the work. Don't rename, narrow, or replace either without explicit user intent.
- **Never bulk-replace an active `ctx.md` or task body.** Make the smallest surgical change that achieves the goal.
- **Done needs acceptance.** A task closes after it is verified, reviewed, and accepted by the user, not just because the steps are done or tests pass.
- **Never manufacture evidence.** Tick only what you ran or what the user said they checked. Accepting the result doesn't prove each listed check was performed.
- **Approvals are the user's.** Record an approval or acceptance only after the user gave it; never approve or close on your own judgment.
- **Preserve decision-relevant state.** "Concise" means concise and decision-relevant, not minimal.
- **Structured state goes through commands.** Never edit a task except through `specdev task` commands. There is no task document to patch, move, or archive.

**Authorization.** "Do this task" authorizes the routine steps inside it: planning, scope inside the stated goal, implementing, verifying, state commands, ticking boxes, closing after acceptance, and tidying `ctx.md`. Don't ask again for those. Ask for real decisions: unclear or growing scope, a genuine failure, anything destructive, and anything public. Git (staging, commits, branches, PRs, merges) and deploys belong to the user unless they delegate them.

## Session startup

When entering a project, or when the user says "continue from specs":

1. Read `specs/overview.md` (durable project backdrop + gotchas).
2. Read `specs/ctx.md` (the current focus). If it names an active task id, run `specdev task show <id>` for its body, version, state, and next step. If it points at a track, read the track and run `specdev track show <slug>`.
3. Before any task command, make sure the server is running with `specdev service start`. Tasks are per project, keyed by the project slug; run commands from that project.
4. Run `specdev check` to see what is broken or drifting before you change anything.
5. If there is no active work (`ctx.md` is just the `# Current Task Context` header and no task is in progress), ask the user what to do, or take the next item from `specs/roadmap.md` or the queue (`specdev task list`). The header-only state is valid, not an error.
6. Read `specs/ideas.md` only for brainstorming or roadmap work, or when `ctx.md` points there. Don't read `specs/cleanup.md` unless the user asks.
7. Identify any `^^^` remarks in relevant specs or stored task bodies (see below).

## Content routing — put each thing in its right home

Content is routed by *when* it lives. This keeps `ctx.md` and task bodies clean.

- **`specs/ctx.md`** — the current focus: a pointer to the active task id and the next action, or a design/fuzzy task with its own checkbox plan. No history.
- **Stored task** — one task, sized to land as one commit: Plan, Acceptance, optional Manual checks, Review, Summary, and concise context or findings.
- **`specs/tracks/<slug>.md`** — a track: ongoing work in one area, rewritten in place, worked unit by unit (see "Tracks").
- **`CHANGELOG.md`** (root) — finished work. `specdev task done` and `specdev track checkpoint` write entries; design tasks in `ctx.md` move here by hand under the archival gate.
- **`specs/roadmap.md`** — committed future direction.
- **`specs/ideas.md`** — noted but not-now ideas.
- **`specs/overview.md`** — architecture, data flow, durable knowledge, gotchas and quirks.
- **`specs/cleanup.md`** — code smells and refactors spotted.
- **`specs/specdev.md`** — friction with specdev itself (see "Friction log"). Created on first use.

`CHANGELOG.md` and `AGENTS.md` live at the project root, not under `specs/`. Content routing does not expand the user's edit scope: if the user limits edits to named files, record follow-ups in the active task with `task edit` and leave other files untouched.

**Forbidden inside `ctx.md`:** `Deferred` sections, `Roadmap pointer` lines, `Gotchas`/`Quirks` blocks, architecture essays, and "completed work is not repeated here" meta-notes. Route them to their home instead.

## The working loop

Content matures in one direction, then closes: `ideas.md` (uncommitted) → `roadmap.md` (committed) → `ctx.md` or the task store (active) → `CHANGELOG.md` (done).

- An idea moves to `roadmap.md` when decided; a roadmap item becomes active work when picked up.
- **Tasks are explicit.** Never create a task or any other specdev record unless the user asks for one — "create a task for X", "track this". Small fixes are direct edits plus normal verification: no task, no history, no CHANGELOG churn. Don't create structure to please `check`; a working-tree `out-of-scope` finding is a warning for exactly that reason.
- **Task ids stay private.** Stored tasks live in the user's own store, so an id like `k7f3` means nothing to anyone else. In anything public (commit messages, `CHANGELOG.md`, `README.md`, docs, the website, PRs, issues) name the task by its title or describe the change; never cite the id. Ids are fine in specs, tracks, `ctx.md` and messages between agents.
- When the user asks for a task, small well-defined work (one commit) becomes a **stored task** through the pipeline below. Split a roadmap item bigger than one commit into several tasks and order them with `depends` links.
- Work that is a sequence of changes in one area ("build the socket service", "rework the importer") fits a **track** better than many small tasks. Suggest one when you see that shape; create it only when the user agrees.
- Design work and big, fuzzy work run directly in **`ctx.md`** with a checkbox plan.
- When nothing is active, the next item comes from `roadmap.md`, `specdev task list`, or an open track (`specdev track list`).

## ctx.md — the current focus (soft template)

`ctx.md` is **concise and decision-relevant, not minimal**. Recommended shape:

- `# Current Task Context: <one line>`
- `State: <not started | in progress | blocked>` for a design task
- `## Plan` with checkbox steps for a design task
- `## Findings` (optional) with concise research or results
- `## Context` with what the next unchecked step needs, or `Active task: k7f3`
- `## Next` with the immediate next action

The file always starts with `# Current Task Context`; append `: <task>` when design work is active. The header **is the identity of a `ctx.md` design task**. The no-task state is header-only.

- When the work is a stored task, keep `ctx.md` to the one-line focus, `Active task: <id>`, and the next action. The plan lives in the stored body.
- **Reconcile after each state change, without asking:** update the pointer and `## Next`, drop stale pointers, status lines, verification counts, and handoff notes that the task or CHANGELOG already records. Never drop open decisions, `^^^` remarks, or findings not recorded elsewhere.
- `## Plan` steps are children, not the task: completing one is never permission to reset or archive.
- `## Findings` (optional): compact research, decisions, results. Never delete without explicit reset intent.
- Tick boxes (`[ ]` -> `[x]`) as you implement, with surgical edits.

## Tracks

A track is a continuous task: `specs/tracks/<slug>.md`, plain Markdown that you edit. It has no stages or implementation scope. It is open while the file sits in `specs/tracks/`; the user closes one by moving or deleting it. One approval covers the track; the user's check at each checkpoint is the review.

Use these sections:

- `# Track: <title>`
- `## Goal`
- `## State` — short bullets: what exists now
- `## Decisions` — short bullets: what was decided and why
- `## Units` — one `###` per unit, in work order; the first is current
- `## Acceptance` — shared checkboxes: exact commands, run at every checkpoint
- `## Learned` — facts measured along the way
- `## Checkpoints` — dated one-liners, newest first, written by specdev

- **Unit:** `### <name>`, a goal line, Plan checkboxes, a few note bullets. Size it as one reviewable step (about one commit). Later units carry only goal and constraints; write their Plan when they become current.
- **Rewrite, don't append.** When a decision changes, replace the old text. Keep State and Decisions to about 15 bullets each; move durable facts to `overview.md`. History is `## Checkpoints` and git.
- **The loop:** work only the current unit and tick its Plan → run every Acceptance command → rewrite State, delete the finished unit's section → `specdev track checkpoint <slug> "<what landed>"` → stop and show the user what changed.
- **Stop at every checkpoint**, even when the next unit is obvious, unless the user said to run several units through. Then checkpoint after each unit anyway and stop at the end.
- `track checkpoint` adds the dated line and a CHANGELOG entry and gates nothing: never call it for a unit whose Acceptance you didn't run, and never write `## Checkpoints` lines by hand.
- New ideas mid-unit go to `ctx.md` under `## Inbox`; on "refresh the track", move them into units, decisions, or Learned and delete them from ctx.
- While a track is active, `ctx.md` is the one-line focus plus a pointer to the track and the next action. A task can run alongside a track when one change needs its own approval.
- Git stays with the user: they commit at checkpoints.

## Friction log

When specdev itself gets in the way — a missing command, a confusing rule or refusal, a check that misfires, a bug — add an entry to `specs/specdev.md` in that project and keep working inside the rules. Never work around a refusal by editing state.

- Entry: date, what you were doing, what happened, the evidence (command and output), and a suggestion. A few lines.
- Not for bugs in the project, and no approval needed per entry. Tell the user in one line that you logged it.

## Stored tasks and the pipeline

A stored task has command-owned fields and one Markdown body. `task new` creates the body from the project's section template and default Acceptance items. The body contract is in `specdev.toml`; read `references/config.md` before editing that file.

Required sections are `## Plan` and `## Acceptance` by default. Default optional sections are `## Summary`, `## Manual checks`, `## Context`, `## Findings`, `## Review`, and `## Spec updates`. The body has no title line or metadata block; the title, id, state, scope, and version come from the store.

**Who owns what:**

- **Commands own:** id, slug, version, status, stage, scope, priority, risk, kind, labels, assignee (the owner), source, parent, draft approval, accepted scope, start baseline, attempts, and history.
- **You own:** body prose through `task edit`, checkbox changes through `tick`, and evidence for Manual checks. Change the title only with explicit intent, through `task set`.
- **The user owns:** approval of drafts (in `specdev tui` with `a`, or by saying so), acceptance of results, waivers, and git: branches, commits, the PR, the merge, the deploy. Specdev never writes to git and never runs project commands; `task done` writes the CHANGELOG entry.

**Ids, slugs, and versions.** Ids are four lowercase base32 characters, such as `k7f3`. Every task command accepts the id or its project-scoped slug. Slugs are 5–40 lowercase letters, digits, and single hyphens; pick 2–4 words describing what the task does, never its number. Name a task created before slugs once with `specdev task set <id> slug <slug> --version <N>`. `task show` prints the version. Writes name the version they read; a stale write is refused. Pass that version to `edit`, `set`, and `link`. If an `edit` conflicts after its first write attempt, it refetches and reapplies the exact edits once. If it still refuses, re-read and reassess; never loop writes.

**Writing a task — keep it short:**

- **Size it for one reviewable commit.** Split larger work into tasks ordered by `depends` links.
- **Write the plan, not the implementation.** A draft is ready when decisions are settled; code comes after approval.
- Acceptance items are exact commands with flags, not prose. Include the repo's hooks and CI (read `prek.toml`, `.pre-commit-config.yaml`, workflows); `[acceptance] default` in `specdev.toml` should hold them.
- **Acceptance commands test behavior.** Use tests, builds, linters, `specdev check`, or a feature run: each must be able to fail because the work is wrong. **Never list `grep` or text searches as Acceptance.** Finding a word only repeats the edit; a quick search while working is fine.
- **A person checks the meaning of spec and docs changes.** Keep repo checks in Acceptance; put each claim in Manual checks as `<file>, <section>: <what must be true>`.
- Manual checks: at most three short items, only what a human must see. Everything else is unnecessary.
- Findings and Review hold the *current* state. Replace superseded entries; history is in `task log` and git.
- Don't restate test counts, dates, or approvals. Say each once.

**Stages, in order** (happy path: draft → ready → in-progress/implement → verify → review → approval → done):

1. **draft** — run `specdev task new "<title>" --slug <slug> --kind <kind>`, choosing 2–4 words for what the task does. Add `--source`, repeated `--scope <path>`, `--priority`, `--risk`, repeated `--label`, `--parent`, or a complete `--body`/`--body-file` as needed. The command prints the id. Fill Plan and Acceptance with `task edit`; patch fields with `task set`. The human reviews with `^^^`; apply instructions and answer dialogue with `&&&` through `task edit`. When the draft is settled, ask the user to approve it. They approve in `specdev tui` (`a` on the draft; `task show` then reports it approved), or say so in chat and you run `specdev task approve <id>`. Then compress resolved dialogue and run `specdev task advance <id>`. It refuses without approval or while `^^^` remarks remain open, and records the approved scope.
2. **ready** — queued. Before the first edit, `specdev task advance <id>` → in-progress/implement, so state and `ctx.md` show the work while it happens. The start makes the actor the task's owner when it has none, and refuses when the task's files overlap an in-progress task's (see "Parallel tasks"); tasks waiting in approval don't count toward the limit.
3. **implement** — code only inside `scope`. Need another file? `specdev task scope <id> add <path>... --reason "..."` *before* touching it; a large expansion means the plan was wrong — say so. Tick Plan boxes with `specdev task tick <id> Plan <n>`; `specdev task advance <id>` → verify refuses while any Plan box is unticked.
4. **verify** — run every Acceptance command yourself and tick each one that passes with `specdev task tick <id> Acceptance <n>`. Specdev checks the ticks, not the commands. During development use focused checks; before ticking, run the full scope the repo's hooks and CI run (same features, targets, flags). Don't rerun a passing broad suite unless code changed since. All pass → `specdev task advance <id>` → review. Any fail → `specdev task advance <id> --to fix`.
5. **review** — judge the diff against Plan and scope, ideally in a fresh session. Write `## Review` with `task edit`; it must contain prose to leave review. Approve → `specdev task advance <id>` → approval. Changes needed → `specdev task advance <id> --to fix`.

**One call instead of three.** When Plan is ticked, Acceptance is run and ticked, and `## Review` is written, run `specdev task advance <id> --to approval`. It walks implement → verify → review → approval, checks and logs each step, and names any failed gate without writing that step. It works from `ready`; `--to implement` is a plain step. It never leaves `draft`: approval is the user's decision. Don't advance stage by stage or run `check` between steps. Never loop `advance` or pipe it through `tail`/`head`; read the full refusal.

6. **fix** — address `## Review` notes, user feedback, or failures; `specdev task advance <id>` → verify. Only a *failed verify* (verify → fix) counts as a repair attempt; past `[pipeline] max_attempts` the task is blocked automatically. Review notes and user feedback (review/approval → fix) are revisions and are logged, not counted.
7. **approval** — write a one-line `## Summary` with `task edit`, then show the user what changed and what remains, and ask them to accept it. Wait for their answer (see below). You may start another authorized task meanwhile; a task in approval doesn't count toward `max_in_progress`.
8. **done** — once the user accepts, run `specdev task done <id>...`. It records acceptance, closes the task in the store, and writes the CHANGELOG entry from `## Summary`. It never touches git. If the user accepted while bookkeeping lags (still `ready` or in-progress), the same command walks the task to approval first, checking every gate; no separate advance is needed. Close tasks *before* the final PR commit, so the commit carries the finished docs; merge and deploy are release events, not part of done. It refuses while Manual checks are unticked or the Summary is missing.

**Blocked** means a real obstacle stops progress: a missing decision, a broken dependency, an exhausted repair budget. Waiting for review, acceptance, a merge, or a deploy is *not* blocked. Run `specdev task block <id> --reason "..."` from any open stage. The user decides where it goes next: `specdev task advance <id> --to <draft|ready|implement|verify|review|fix>`.

**Dropped** means the user decided the task won't be done: superseded, duplicate, or out of date. `specdev task drop <id>... --reason "superseded by k7f3"` works from any open status, blocked included; it records the reason and marks the tasks dropped, with no CHANGELOG entry. Never block a task as a stand-in for "won't do".

**Parallel tasks.** Several tasks may be in progress at once: at most `[pipeline] max_in_progress` (0 = unlimited, the default; 1 is one at a time). Tasks in approval don't count.

- **Owner:** a start makes the actor the task's owner (`assignee`) when it has none and never replaces one. Hand a task over with `specdev task set <id> --assignee <name> --version N`.
- **Overlap:** the store keeps the repository files each task's scope covers, and a start whose files overlap an in-progress task's is refused, naming the tasks and paths. Go ahead only with a real reason: `specdev task advance <id> --overlap "<reason>"` logs it on both tasks.
- **Planning:** `specdev task next` says which ready tasks can start together and why the others wait (`depends` links, files shared with a task in progress, the limit); `specdev task conflicts [<id>]` lists pairs of open tasks that plan to change the same file. Both read scopes an agent wrote: they shape the plan, and `check` guards the real changes.

## Approval and closing

Approval is a state, not text: the task body is the record of what was approved, and nothing is quoted.

- **Draft approval:** the user presses `a` on the draft in `specdev tui`, or says "approved" (or a plain yes to your request) in chat; in the chat case you run `specdev task approve <id>`. If the user approved in the TUI, don't ask again: compress and advance.
- **Acceptance:** a clear yes to the result you presented when no requested work is left; then run `specdev task done <id>...`. Don't ask again in another form.
- Partial praise is not acceptance: "the icon looks good, but fix the filter" → revision (`--to fix`), not done. If the user limits scope, edit the body or drop the items first, so the body says what is accepted.
- Acceptance covers what the user saw. If you change code afterwards, re-verify; if the change is material, show it and get acceptance again.
- A batch yes covers only the ids you just presented together. Never unrelated, future, or unfinished tasks. Name the ids back in your reply.

**Manual checks** gate `done`; each must be ticked with how it was resolved:

- `- [x] <check> — agent: <what you ran or looked at>` — you did it (e.g. browser automation, curl).
- `- [x] <check> — user: "<their words>"` — the user said they did this specific check.
- `- [x] <check> — waived by user: "<their words>"` — the user explicitly skipped it.

Add the evidence with `task edit`, then tick the item with `specdev task tick <id> "Manual checks" <n>`. Accepting the result does not tick specific checks by itself. If required checks remain, list them in one short line and ask once: check, or waive? Don't make the user walk a long checklist; that's why Manual checks stay at three items or fewer.

**Closing** (agent-owned after acceptance, no further permission): `specdev task done <id>...`; use `--dry-run` first for a batch, then reconcile `ctx.md`. The worktree is now ready for the user to commit. "Ready to commit" means the whole worktree passes `specdev check` and the repo's hooks, not just the task.

**Defects after close:** the task stays done. Create a follow-up with `task new`, then link it with `specdev task link <new> depends <old> --version N`. Before close, use `--to fix` on the open task instead.

## specdev check

Pipeline commands enforce their body gates. Run `specdev check` once per logical step (after implementing, before handing work back, before the user commits), not after every state command. Errors exit 1; warnings don't. Size warnings for files you didn't touch are summarized in one line; they aren't regressions, so don't chase them mid-task (`--verbose` lists them).

- **Contract:** required sections, valid stored bodies, existing task links, and current `ctx.md` references. Commands validate body edits before storing them.
- **Scope** (`out-of-scope`): changed files from git outside the scope of every task in progress (every task in approval when none is); a path any of them covers is fine. Add the rest with `task scope add --reason`, or revert the change. When the message says the file is `in scope of` another open task, the change belongs to that task — switch tasks rather than widening this one. `specdev check --task <id>` guards with that task's scope and baseline alone. A small direct fix is fine; fix it and move on, and don't create a task just to silence the warning. Anything under `specs/` and the project's `[scope] always_allowed` globs never count. Files already changed when the task started are recorded as its baseline and don't count until you edit them again — never widen scope just to cover someone else's changes. Prefer exact paths; use a glob only when the task really edits most of what it matches.
- **Parallel tasks:** several may be in progress at once, each with one owner, and none of that is a finding. An overlap is refused at the start, not here (see "Parallel tasks").
- **Quality** (`quality-*`, `md-table`, `ascii-diagram`): files over line or word limits, Markdown tables, or ASCII diagrams. Act on them: split the task, route content out of `ctx.md`, or compress older CHANGELOG entries.
- **Format** (`unformatted`): run `specdev fmt` rather than re-wrapping spec files by hand.
- **Local skill** (`skill-stale`): the project's `.agents/skills/specdev/` drifted from this specdev version — a stale stamp, modified, or missing file. Fix with `specdev skill update`; don't hand-edit an installed skill.

**Refusals are the safety net.** A command that would violate a gate refuses and prints the diagnostic. Fix the cause in the body with `task edit`/`tick`, or with the right state command; never work around a refusal by bypassing the CLI.

## CLI tools

Every flag, gate, and exit code is in `references/cli.md`; read it before using an unfamiliar command.

- `specdev service start` — required before task commands.
- `specdev task new <title> --slug <slug> --kind <kind> [--body … | --body-file <path|->]` — create a draft with a readable name.
- `specdev task show <id|slug>` / `specdev task list [--status …] [--kind …] [--priority …] [--label …] [--assignee …]` — read a task (its header names the owner) / filter the queue; list includes the slug and owner columns.
- `specdev task edit <id> --version N --old … --new …` — ordered exact-match body edits; repeat pairs.
- `specdev task tick <id> <section> <n> [--undo]` — change the 1-based checkbox in a section.
- `specdev task set <id|slug> --version N --title … --kind … --priority … --risk … --label … --assignee … --parent … --source …` — patch fields; pass only what changes; `--assignee` hands the task over. Name or rename once with `specdev task set <id|slug> slug <slug> --version N`.
- `specdev task scope <id> add|rm <path>... --reason "..."` — change scope with a recorded reason.
- `specdev task approve <id>` (after the user approved in chat), `specdev task advance <id> [--to <stage>] [--overlap "<reason>"]`, `specdev task block <id> --reason "..."` — approval and movement.
- `specdev task done <id>... [--dry-run]` / `specdev task drop <id>... --reason "..."` — close accepted work / mark work that won't be done.
- `specdev task comment <id> --kind comment|report|review|remark --body "..."` — append an event; omit `--body` for stdin.
- `specdev task link <id> blocks|depends|relates|duplicates <other> --version N [--remove]` — change a directed relationship.
- `specdev task log <id>` / `specdev task brief <id> [--last N]` — history / task, links, and recent comments.
- `specdev task next` / `specdev task conflicts [<id>]` — which ready tasks can start together / pairs of open tasks that plan to change the same file.
- `specdev track list` / `specdev track show <slug>` / `specdev track checkpoint <slug> "<summary>"` / `specdev track new <slug>` — file-based track workflow.
- `specdev check` / `specdev status` / `specdev scan` / `specdev fmt` / `specdev stats [paths]` — diagnostics, health, remarks, formatting, and Rust stats.
- `specdev init` — never pass `-y` (trust for `specdev-server`) unless the user tells you to.
- Global `--as <name>` names the actor; `--format json|toon` selects machine-readable output.

## Formatting specs

People read specs, tracks, and rendered task bodies in terminal editors and in `specdev tui`. **Make every spec easy to skim and pleasant to look at:** the important parts should stand out at a glance, and a reader who sees only the highlighted text should still get the point. Apply this whenever you write or rewrite spec text or a task body.

**Highlight what matters:**

- **Bold** decisions, requirements, risks, outcomes, warnings, and key terms. Bold the exact words that carry the point, not whole sentences.
- **Lead-in labels** open bullets and paragraphs that matter: the topic's name, or `**Decision:**`, `**Why:**`, `**Risk:**`, `**Open:**`, `**Next:**`.
- `Inline code` for every command, flag, path, identifier, config key, and literal value.
- *Italics* for a term on first use, or a light caveat.
- Link related spec and track files with Markdown links; refer to related tasks by id, such as `k7f3`.

Highlighting is signal: if most of a line is bold, nothing stands out.

**Give the page a shape:**

- `##` sections with a one-line opener that says what the section is for; `###` sparingly.
- Numbered lists for steps, bullets for sets, checkboxes for work, nested bullets for detail.
- One idea per bullet. Split a bullet that carries several ideas into a lead-in with nested bullets.
- Paragraphs of at most about four lines, with a blank line after each.
- A blank line between bullets when any bullet in the list runs past about two lines (roughly 160 characters). Short lists and checkbox plans stay tight.

**Keep it plain and portable:**

- Simple English, short sentences, no filler. Keep decisions, facts, and next steps; drop narration, hedging, and background the reader already has. If `check` reports `quality-words`, cut before you split.
- No Markdown tables and no ASCII diagrams: use bullets and numbered steps. A one-line `draft → ready → done` is fine.
- No callout blocks (`> [!NOTE]`): remarks can't attach to them. Use a bold label.
- **Specs record decisions, not code.** Code blocks hold short literal snippets only: types and data shapes, function signatures, file formats, commands, and config, each with a language tag. Never paste whole source files, routine function bodies, or test code. Describe each test in one line.
- Soft wraps: one line per paragraph or bullet; `specdev fmt` fixes hard wraps in spec files.

Format what you write. Don't restyle text you aren't otherwise changing unless the user asks.

## Marker protocol

`^^^` and `&&&` are line-start markers used **only inside specs, tracks, and stored task bodies**:

- `^^^` = user remark. Its wording makes it one of two kinds:
  - **Dialogue** — it asks something: ends with `?`, or uses asking words (why, what do you think, should we, which, how about, not sure). `^^^ should we split this`, `^^^ why not use X?`
  - **Instruction** — everything else: imperatives and verdicts. `^^^ make a task from it`, `^^^ already done, remove`, `^^^ right`, `^^^ not yet`
- `&&&` = agent answer addressing a nearby dialogue `^^^`.

Rules:

- Never write `^^^`; that marker belongs to the human. Answer with `&&&`.
- Add the `&&&` answer adjacent to its `^^^`; don't delete a dialogue `^^^` line. An applied instruction's `^^^` line is removed (see below).
- Leave a remark you can't resolve as `^^^` with no answer.
- Never use these markers in code, comments, or conversation.

## Addressing remarks

1. Read the spec or run `specdev task show <id>`, find all `^^^` remarks, and classify each by its wording.
2. **Instruction:** check its premise against the repo, apply it, delete the `^^^` line, and fold the result into the nearby prose. In a stored task, make the exact changes with `task edit`; in a spec file, make a surgical edit. No `&&&`; the edit is the answer.
3. **Instruction you shouldn't apply** — its premise is false ("already done" but it isn't), or it is destructive or unclear: don't apply it; add an adjacent `&&&` with `task edit` or a file edit, giving the evidence and leaving the `^^^`. It is now dialogue.
4. **Dialogue:** answer with an adjacent `&&&`, or leave it open if you need the user. When a remark corrects nearby prose, update that prose too.
5. Don't start code while relevant `^^^` remarks are unresolved. For stored tasks, draft → ready also refuses while any remain open.
6. Reply with what was applied, what was answered, what remains open, and the next step.

## Context compression

Compress only on **explicit user request** ("compress / fold / condense the `^^^`/`&&&` dialogue"). Approving a draft task counts as that request for that task body. A general "rewrite for clarity" is not.

- Fold each resolved `^^^`/`&&&` pair into the adjacent prose, removing the markers and the back-and-forth.
- Keep each decision next to the assertion it concerns; never move pairs into a detached Q&A section.
- Keep unresolved `^^^` remarks as-is, and the rest of the plan, findings, and context at their existing detail.
- In a stored task, compress with `task edit`; in a spec file, edit surgically.

See `references/examples.md` for before/after examples and the stored-task command flow.

## Archival

- **Stored tasks:** run `specdev task done <id>` once the user accepts the result, before the final PR commit (see "Approval and closing"). That is the only way a stored task finishes.
- **`ctx.md` design tasks:** archive only when all three hold: every Plan box is `[x]`; the titled task itself (not one step) is finished; and the user explicitly asks to archive, close, or reset. `specdev status`'s archive nudge means *ask*, not archive. Then move the task into `CHANGELOG.md` as a dated block at the top, move durable findings to `overview.md` and remaining work to `roadmap.md`, and reset `ctx.md` to the header.

## Before mutating a spec

Classify the change in one line before editing:

- **tick a step** — `[ ]` -> `[x]`; nothing else.
- **update findings/context/review** — decision-relevant state for the current work; use `task edit` for a stored body.
- **task state change** — use the `specdev task …` command, never a body edit.
- **add a future idea** — to `ideas.md` or `roadmap.md`.
- **compress** — fold resolved `^^^`/`&&&` dialogue into prose.
- **archive** — per "Archival".

Ask first (never infer): renaming a task, archiving a `ctx.md` design task, editing `CHANGELOG.md` by hand, deleting findings, compressing. Routine `ctx.md` reconciliation after a state change needs no permission. Make the smallest change: re-read the task or section, then patch it.

## Behavior

**Do:**

- Start with `overview.md`, `ctx.md`, and `specdev check`.
- Keep `ctx.md` concise and route other content home.
- Put one-commit work in stored tasks and change them only with `specdev task` commands.
- Declare scope before touching a file; run the Acceptance commands yourself and tick only what passed.
- Run `specdev check` once per logical step and before handing work back.
- Record the user's acceptance from the conversation and close the task yourself.
- Preserve user wording, `^^^`/`&&&` pairs (until compression), and open questions.

**Do not:**

- Try to find, patch, move, or delete a task outside the CLI; the task exists only in the store.
- Work around a refusal by bypassing commands or state gates.
- Tick Acceptance boxes you didn't verify, or Manual checks without the evidence suffix.
- Close a task without the user's acceptance, or park finished work as `blocked`.
- Create branches, commits, PRs, merges, or deploys unless the user asks.
- Rename, narrow, or archive the task without explicit intent; bulk-replace an active `ctx.md`.
- Delete findings or `^^^` remarks; relocate resolved pairs into a Q&A transcript.
- Put deferred items, roadmap pointers, gotchas, or architecture essays in `ctx.md`.
- Use Markdown tables or ASCII diagrams in specs.

## Gotchas

- `^^^`/`&&&` are for specs, tracks, and stored task bodies only.
- `ctx.md` should represent reality; if it is stale, update it before starting.
- The no-task state (`ctx.md` header only, no active task) is valid.
- Several tasks can be in progress at once, up to `[pipeline] max_in_progress` (0 = unlimited, the default). `advance` refuses a start past the limit, and one whose files overlap an in-progress task's unless `--overlap "<reason>"` is given. Tasks in approval don't count, but close accepted tasks before moving on.
- `check`'s scope test reads uncommitted changes vs `HEAD`, minus the task's start baseline. Several tasks may share one commit; the user decides.
- `roadmap.md` is committed direction; `ideas.md` is not. Don't blur them.

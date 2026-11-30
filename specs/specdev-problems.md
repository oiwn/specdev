# specdev for multi-agent crews: direction and work items

A working document for the next specdev releases. With multi-agent crews, the volume of task data and agent context grew past what file-based tasks handle well. This file holds the agreed direction, the open decisions, the candidate work items that tasks are cut from, and the evidence behind them. The main concern is **token consumption and wall-clock time**.

How to use it:
- **Direction** is what we agreed; change it only by discussion.
- **Open decisions** must be settled before the work items that depend on them.
- **Work items** are candidate tasks. When one becomes a task, note its id next to it; when it's done, delete it here (CHANGELOG keeps the record).
- **Evidence** holds the measurements and the problems (P1–P12) that the work items cite.

## Direction (agreed 2026-11-25)

### Three layers

1. **Specs stay Markdown in git.** `overview`, tracks, roadmap, ideas: prose with `^^^`/`&&&` dialogue. Tracks are edited only by the orchestrator (and the human).
2. **Work state moves to a store.** Tasks (prose fields, stage, log, scope, approvals), worker reports, messages, and agent memory. Commands write the store, never a file the agent is editing, so file-changed churn (P1) and whole-file reads (P2) go away.
3. **Views are generated** from the store: a worker brief, an orchestrator digest, and a Markdown review view of a task for the human.

### The store

- **SurrealDB Cloud first, behind an adapter.** The adapter exposes a small, fixed set of task-management and edit operations, not general queries, so a second backend (embedded SurrealKV, as in 0028) can be added later. The operator registers the cloud instance.
- **specdev-server owns the connection and credentials**, as it already does for the Jev key; the CLI talks to the server over the existing socket protocol (0040).
- **One operator for now.** Several people are possible later; each record carries a version and every write states the version it read (optimistic locking), so concurrent agents can't silently overwrite each other.
- **Agent memory lives in the same store:** project facts and insights the orchestrator can query instead of re-reading specs.
- **Done tasks leave the working tree.** They stay in the store; `CHANGELOG.md` in git remains the record of finished work.

### Who knows what

- **Only the orchestrator knows specdev.** It loads the specdev skill, plans and authors tasks, and moves their state. A worker never loads the specdev skill and never reads a task: it gets a brief and answers with a report.
- **A brief is assembled, not generated.** specdev is a CLI and never runs a model. The orchestrator writes a task's fields (goal, unit steps, allowed files, checks, notes) through commands when it plans the task. `specdev task brief <id>` then deterministically assembles those stored fields into a short handoff (target: about 300 words) with the exact report command. That keeps the authoring with the orchestrator and the assembly in specdev.
- **Reports and messages go through a mailbox in the store.** A worker answers with `specdev report` (structured fields, capped size; refused when too long). Any agent can leave a message for another (`specdev msg send`), and an agent reads its own (`specdev inbox`). specdev only stores messages: it never pushes into a pane. Waking an agent stays a `herdr` call by the orchestrator, consistent with "specdev doesn't drive the workspace".
- **Worker slots are dynamic.** Panes are generic slots, not fixed roles: the orchestrator assigns a role per prompt (two coders on two tasks, or a coder plus a researcher meanwhile). The project declares what each slot *can* do (model, vision, browse, paid API), not what it *does*. Each assignment (task or unit, agent, role) is recorded in the store, and "one task in progress" becomes one per assignee.
- **A fresh worker per unit.** Because a brief is complete and small, the orchestrator resets a worker for each unit instead of carrying one context through a whole task (P8, the largest measured cost).

### Design principles that change

These need edits in `AGENTS.md` once the store lands:
- "human-readable, human-editable spec and context files" now holds for specs, not tasks; tasks are human-*reviewable* through a generated view.
- Task state no longer lives in git; the CHANGELOG does.
- specdev-server gains a network connection to the store (opt-in, configured by the operator).
- Unchanged: specdev never launches agents outside `ws up`, never runs models, never runs project commands, and never writes git.

## Open decisions

1. **Release split.** Do the no-store items (Phase 1) ship as 0.5.3 and the store as 0.6, or does 0.5.3 already start the store?
2. **Human review of a task.** Render the task as Markdown in `$EDITOR` (helix) with `^^^`, then import the edits back (`specdev task edit`); review it in the TUI only; or both?
3. **The adapter's operation set.** Candidate list: task create, get (whole or one field), set field (versioned), transition, log append; report put and list; message send, inbox, and mark read; memory put and query; archive. Anything outside it is refused.
4. **Offline behavior.** When the cloud store or the server is unreachable: refuse all state commands, or queue writes locally and sync later?
5. **What may leave the machine.** Task prose, file paths, and reports go to the cloud store. Is anything excluded (for example code snippets in reports), and is the opt-in per project?
6. **Migration.** Import the open tasks into the store and keep `specs/tasks/done/` as is, or import the done ones too and delete the folder?
7. **Where the slot declarations live.** `.ws.ron` (next to the layout), `specdev.toml`, or the store; and where project role descriptions live (also in `specs/ideas.md`).
8. **The orchestrator's wait.** `specdev inbox --wait` could block until a worker's report arrives, which folds the herdr wait and the report read into one call (P9). Is a blocking read on the store acceptable, given that a crashed worker never reports and the wait must time out into a `herdr` check?
9. **Scope as record or gate.** Today scope is declared up front (about 2.9 `scope add` calls per task). Alternative: record the files actually changed from git at review time and judge them against the plan; a big mismatch stops the task.
10. **Delegated approval.** A grant the human records once (`specdev grant approve --to <agent> --track <slug>`), visible to a harness or reviewer (P6). Is that the shape?

## Work items

### Phase 1: no store needed

- **W1. Workers stop loading specdev** (P8). The managed `AGENTS.md` block (`src/init.rs`) tells every agent to load the specdev skill, and the crew skill's step 1 says "follow the specdev skill". Change both: workers follow their prompt and the crew skill only. Saves about 73 k tokens a run in skill loads alone.
- **W2. Dynamic slots in the crew and orchestrator skills.** Drop the fixed coder/tester/researcher roster; the orchestrator assigns the role per prompt and may run several workers of one kind. Same release: drop the word "stand" for scratch workspaces, teach herdr timeouts in ms, and add the crew rule "never start or restart long, paid or shared-state runs unasked" (P12).
- **W3. Quiet command output** (P4, P9). One line on success, full text on failure; stop repeating the baseline note on every `advance`.
- **W4. Command shapes that fail less** (call log). The most common failures are argument shape (`scope` without `<ID>` or `--reason`) and agents trying to walk out of draft; make errors name the fix in one line, and consider `--reason` optional.
- **W5. Small friction fixes** (P12): built-in `grade huge` lifts the scope cap; `.ws.ron` rejects unknown fields; a project overlay (`LOCAL.md`) that skill reinstall keeps; `ws apply` adds missing tabs without restarting agents.
- **W6. Track over its word limit** (P11). A warning that's always on teaches agents to ignore warnings: a track over its limit needs either a compress prompt or a higher, per-track limit.

### Phase 2: the store

Worked in the track `specs/tracks/task-store.md` (opened 2026-11-25; merged into `specs/tracks/workflow.md` 2026-11-30), which holds the task layout, mailbox, audit log and unit plans.

- **S1. Store adapter and SurrealDB Cloud backend** in specdev-server: the operation set (decision 3), versioned writes, credentials in the server.
- **S2. Tasks in the store.** Task commands read and write the store; migration (decision 6); the Markdown review view and `task edit` (decision 2); done tasks archived in the store, `CHANGELOG.md` entries unchanged.
- **S3. Views.** `task brief` for workers and `task digest` for the orchestrator (state, the latest report per agent, open gates).
- **S4. Mailbox.** `report`, `msg send`, `inbox`, with size caps; reports for track work too (P3, P12); optionally `inbox --wait` (decision 8).
- **S5. Assignments.** An assignee per task or unit; one in progress per assignee (P5).
- **S6. Scope from git** (decision 9).
- **S7. Delegated approval** (decision 10).
- **S8. Agent memory** in the store, queried by the orchestrator.
- **S9. TUI on the store**: tasks, reports and inbox shown from the store.

## Evidence

### Setup and run

- **Crew (downstream project, specdev 0.5.2):** one orchestrator (Claude Code) that talks to the human, owns specs and task state, and reviews; two opencode workers on GLM-5.4 in herdr panes; one human who approves and accepts.
- **Work:** 6 tasks from idea to done in about 9–10 hours, two workers in parallel most of the time. The result was good; the process was slow and expensive.
- **Finished task files:** 990–1,795 words each (about 3–4× their draft size); worker `## Findings` of 372–838 words per task; 17–27 `## Log` entries per task.
- **Loaded per session:** the specdev skill (about 5,500 words) and the orchestrator skill (about 960 words), about 6,400 words before any work.
- **Done tasks in this repo:** `specs/tasks/done/` holds 39 files, about 39 k words, that are not read back in normal work.

### Measured cost

From the Claude Code session JSONL and the opencode SQLite database (tokens only: opencode records $0 on a coding plan):

- **Whole run:** about 317 M cached input tokens read, about 663 k output tokens, 1,306 turns.
- **Workers (8 sessions):** 825 turns, 1,447 tool calls; 2.87 M fresh input and 231 M cached (73 % of the run); 373 k output.
- **Orchestrator (1 session):** 481 turns; 0.62 M written to cache and 86 M cached read (27 %); 290 k output.
- **Average context re-read per turn:** about 280 k tokens for a worker, about 180 k for the orchestrator.
- **Provider view (operator, 2026-11-25):** the GLM provider's stats show 412 M tokens for that day, 404 M of them cached (98 %). That is well above the 234 M the opencode database shows for the workers. Not explained yet: other GLM sessions that day, or calls the opencode database doesn't record (for example compaction or title generation). Either way, cached re-reads are nearly the whole bill, which makes context length × turns the cost driver.

Ranked by measured cost:

1. **Long-lived worker contexts.** The two longest worker sessions used 142 M cached tokens, 45 % of the run (127 min, 246 turns, 84.5 M; and 72 min, 154 turns, 57.5 M).
2. **File reads are most of the new context.** 405 worker reads returned 2.35 M characters (about 590 k tokens) and 479 shell calls 1.16 M characters; edits and writes were only 32 k characters.
3. **Orchestrator coordination turns.** 77 of 481 turns (16 %): 46 herdr calls (wait, rename, read screen) and 31 specdev calls, about 14 M cached tokens.
4. **Task files.** Workers: 46 task-file reads, about 57 k tokens (10 % of worker reads). Orchestrator: 20 "file changed on disk" notices (18 on task files), about 22 k characters; each costs an extra Read and an extra turn.
5. **Skill loads:** 19 in worker sessions, about 73 k tokens, repaid after every reset.

### specdev call log (November, all local projects)

From `~/.specdev/logs/calls-2026-11.jsonl`, 1,793 calls:
- **Per task:** 68 tasks; mean 9.2 commands per task, median 9, max 42; about 2.9 `scope` and 2.9 `advance` per task, 1.0 `set`, 0.7 `approve`, 0.9 `done`, 0.6 `show`.
- **`check`:** the most frequent command, 365 calls (20 %); only 9 exited non-zero.
- **Failures:** 145 calls (8 %), each a wasted round trip; `task advance` 34, `task done` 19, `ws up` 13, `task scope` 12.
- **Why task commands fail:** another task already in progress (6); `scope` missing `<ID>` or `--reason` (11); `advance`/`done` on a draft (9); gates such as a missing `## Review` or `## Summary`, unticked Acceptance, or an advance that would break `check`.

### Problems

- **P1. State commands rewrite the file the agent is editing.** `task scope add`, `set`, `approve`, `advance` and `done` rewrite the task Markdown while the orchestrator edits its prose; the harness reports "file changed on disk" and the next Edit needs a fresh Read. Measured 20 notices in the run. The cost is extra turns, not bytes.
- **P2. One file is the spec, the report and the history.** Plan, Acceptance, worker reports, review, summary and the log share one growing file with no partial read; the orchestrator sliced it with `awk`, workers read others' reports to find their instructions, and `task show` doesn't print the sections needed to act.
- **P3. Worker reports have no size limit and no fixed place.** Prompts asked for 4–6 bullets; bullets grew to 80–200 words, Findings to 372–838 words per task, and some reports landed in the wrong task file.
- **P4. Lifecycle ceremony.** About 8–10 state commands per task (new, set source, set depends, scope add several times, approve, advance twice, advance to approval, done). Scope grew once or twice per task (a `main.rs` match arm, `Cargo.lock`, `AGENTS.md`); `quality-scope` fired at 7 entries on an ordinary task; `advance` repeats the baseline note every time.
- **P5. One task in progress doesn't fit a parallel crew.** Two tasks were really in progress; one had to stay `ready` or `draft`, `check` flagged the other task's files as out of scope, and tasks were advanced in an order chosen to satisfy the rule.
- **P6. Approval can't be delegated.** The human said "approve what's necessary", but the harness still blocked the agent's `task approve` until the human said it again; there's no recorded, checkable delegation.
- **P7. Acceptance runs per task at full width.** The full `fmt` + `clippy` + `test` ran about 5 times in a day, minutes each; one run hit an unrelated flaky test, another failed on the other worker's in-progress edit. In a shared tree, a full-suite result says little about one task.
- **P8. Long worker sessions and skill reloads.** Workers keep one context for a whole task, often past 100 turns, and reload the skills after each reset; nothing helps a worker start fresh mid-task.
- **P9. Orchestrator polling and bookkeeping turns.** Waiting, renaming panes after resets, reading screens and advancing state each take a turn that re-reads about 180 k tokens.
- **P10. The specdev MCP server was unreachable.** The downstream config still points at an MCP server, which specdev removed in 0040 (replaced by specdev-server over a Unix socket). The config is stale; the open question is only how the CLI's text output compares with structured output for agents.
- **P11. Track and ctx upkeep is manual.** The orchestrator hand-edits `ctx.md` and the track after tasks close; the track sits over its word limit (3,357 / 3,000), so `check` warns on every run.
- **P12. Friction log (downstream project):**
  - no WONTDO close (resolved: `task drop`);
  - built-in `grade huge` doesn't lift the scope cap when the project defines no grade tables;
  - workers have no declared capabilities, so the orchestrator did a vision review itself instead of delegating;
  - no report slot for track work: reports lived in pane scrollback;
  - opencode workers fall back to Plan mode after `/new`, and a grep for "Plan" also matches model labels such as "Coding Plan";
  - `.ws.ron` `Agent` silently ignores unknown fields, against the `workspace` skill;
  - reinstalling the managed skills overwrites the project's local notes;
  - a worker restarted a 20-minute shared run unasked and broke another agent's session;
  - a new `.ws.ron` tab needs a full `ws down && ws up`, which kills every agent's context.

### The downstream crew-model proposal (superseded in part)

The project proposed a declared roster in `.ws.ron`: `role` (orchestrator, worker, subject), `does`, `can`, `model`, `skills`; reports in task files and a `## Reports` section of tracks; per-agent-kind reset recipes as `specdev ws reset <agent>`; project overlays; `ws apply`. What we keep and what changes:
- **Kept:** `can` and `model` per slot; the subject role (an agent under test that gets no crew skills and no repo); project overlays; `ws apply`; the shared-state rule.
- **Changed:** no `does` per slot, since roles are assigned per prompt (dynamic slots); reports go to the store's mailbox, not into files.
- **Rejected:** `specdev ws reset`, because it wraps an agent operation and specdev doesn't drive the workspace. Reset recipes per agent kind belong in the orchestrator skill.

## Appendix: herdr notes (for the herdr owners)

- **`/new` drops the agent's name.** After every reset (8 of 8) the pane lost its name, so `herdr agent wait <name>` returned `agent_not_running` until the orchestrator ran `herdr agent rename`.
- **Long waits end in an error.** Waits of 30 and 50 minutes returned `{"code":"timeout"}` while the agent was still working.
- **A turn can end while the agent's own background job runs.** opencode ended its turn with "compiling in the background, I'll pick up when it reports back" and never resumed by itself.
- **`agent read` returns raw TUI scrollback** (borders, footers, spinners); it was the only way to see what a worker said outside the task file.
- **`agent wait` and `agent list` return verbose JSON** that has to be filtered with `jq` on every call.
- **`--timeout` is in milliseconds;** `--timeout 3600` returns at once and looks as if the agent finished.

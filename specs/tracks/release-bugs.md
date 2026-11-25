# Track: release bugs

## Goal

Collect the bugs that must be fixed before the next release in one place, and fix them one unit at a time. A fixed unit leaves this file once it has a checkpoint: its line in `CHANGELOG.md` and git history keep the record.

## State

- Fixed and moved out (2026-11-22 to 2026-11-24, see `CHANGELOG.md`): the `ws up` agent-start race in fish panes, an error on an open wait line, the TUI blinking on first load, the skill-source symlinks (the root package is the CLI now), and the TUI `&&&` follow-up (confirmed live), and the server-backed e2e tests failing under `--no-default-features`. `e` and `d` on a marker block stay as they are (operator, 2026-11-24).
- 2026-11-24: two agent friction logs folded into `## Agent friction` (seven entries; one fixed).
- Two open units (2026-11-25): TUI right padding for every remark kind; keeping the selection centered in long lists. Left open from the last one: `ci.yml` runs only `cargo test --locked`, so CI doesn't run `--no-default-features`; this track's Acceptance does.

## Decisions

- **One unit per bug.** Each unit names the evidence and the test that would have caught it; its Plan is written when it becomes current.
- New bugs go here as new units. Bugs that are part of an open task (for example the website check in [0047](../tasks/0047-website-pages-deploy.md)) stay with that task.

## Units

- [ ] **TUI: right padding for every remark kind.** Reported by the operator (2026-11-25): in the TUI, only `^^^` remarks on bullets get right-hand padding; remarks in other places (after a paragraph, a heading, a top-level line, `&&&` answers) don't. Every remark block should be padded the same way. The test that would have caught it: a render test per remark position (bullet, paragraph, top level, answer) checking the right padding. The Plan is written when this unit becomes current.
- [ ] **TUI: hard to reach the last items of a long list.** Reported by the operator (2026-11-25): in a tall list, the selection runs to the bottom edge before the view scrolls, so the last items are hard to pick. Wanted: keep the selected item vertically centered (scrolloff-style), clamped at the top and bottom of the list. The test that would have caught it: a render test on a list taller than the view, checking the selected row's position while moving down to the last item. The Plan is written when this unit becomes current.

## Agent friction

Friction with agents at work: this repo's crew (orch, coder, tester) and other projects' crews, with other projects reduced to the general lesson. Wasted turns, rule misreads, scope slips, and agents misreading their tools or each other. **Log first, fix later:** every so often the operator and orch pick a few entries and turn them into a rule, a skill change, or a specdev change; those get marked **fixed** with where the fix went. Entry format: date and a short title; what happened; evidence; cause, if known; suggestion.

- **2026-11-24 — coder researched its own edit tool instead of doing the cut-over.** **Fixed** (2026-11-24): the rule is in `AGENTS.md` Working rules ("Deleting a file (`git rm`) or rewriting it whole with the write tool is fine; sed/python scripts are not").
  - **What happened:** on the 0048 cut-over (delete the old `App` and `render.rs`, shrink `tui.rs`), the coder started probing how its edit tool behaves on large deletions. Its plan: "each edit replaces a region plus the first line of the next region with just that line". That's token spend unrelated to the task.
  - **Evidence:** coder pane, 0048 cut-over turn: "The edit tool can't reach files outside the repo, so I'll skip the probe and structure every deletion so the replacement is never empty".
  - **Cause:** orch's prompt said "use the edit tool only, no sed/head", after the coder had admitted to `sed`/`head` slips in the previous round. For a cut-over that removes about 2,000 lines, that rule pushed it into piecemeal deletions. The `AGENTS.md` rule ("patch/edit tools, not ad-hoc scripts") doesn't say whether whole-file operations are allowed.
  - **Fix in the moment:** orch allowed `git rm` for the whole file and a full rewrite of `tui.rs` with the write tool; the cut-over then finished in about 8 minutes.
  - **Suggestion:** `AGENTS.md` Working rules: "Deleting a file (`git rm`) or rewriting it whole with the write tool is fine; sed/python scripts are not." Orch prompts state the allowed tools for big structural changes up front. A worker that starts researching its own tooling stops and asks.

- **2026-11-23 — the orchestrator skipped delegation.**
  - **What happened:** a screenshot review (8 page captures plus HTML checks) was done by orch alone, although the plan had the tester free. The worker models' vision ability was unknown, there was no task file to report into, and resetting an opencode worker costs manual steps.
  - **Suggestion:** record each agent's model and abilities (vision, browse, paid API) in `.ws.ron` once specdev supports it (proposal in [specdev-problems.md](../specdev-problems.md)); until then, in the project's docs. Hand visual review to a vision-capable agent (planned: the `orchestrator` skill delegates by ability, [release-0-5-2](release-0-5-2.md), unit 10).

- **2026-11-23 — a page capture was trusted over the page.**
  - **What happened:** an agent judging pages through captures reported "no grid" and "future date". The grid was below the 4,000 px capture, and the date was today's. The vision model also missed real defects on the same pages: leaked plan-intent paragraphs and unfilled placeholders.
  - **Suggestion:**
    - give vision today's date and tell it the capture is truncated;
    - offer full-page or block-targeted captures;
    - always pair vision with HTML checks.

- **2026-11-23 — an agent under test is a subject, not crew.**
  - **What happened:** a sandboxed opencode agent that orch drives like a worker has no repo and must not load the crew skills, so it isn't crew. Its reports exist only in pane scrollback (`herdr agent read`).
  - **Suggestion:** treat it as a `subject` role (proposal in [specdev-problems.md](../specdev-problems.md)). Have it end with a fenced report block the orchestrator can extract, as the headless runner already does with the judge's json.

- **2026-11-23 — "stand" means two things.**
  - **What happened:** the specdev `orchestrator` skill calls scratch workspaces "Stands", while a project can use "stand" for one of its own environments (a verification stand), so the two got confused.
  - **Suggestion:** in project docs, say "scratch workspace" for the former. The skill drops the word too (planned: [release-0-5-2](release-0-5-2.md), unit 10).

- **2026-11-23 — herdr `--timeout` is in milliseconds.**
  - **What happened:** `herdr agent wait <name> --timeout 3600` returned `timeout` at once and looked like the agent had finished.
  - **Suggestion:** always write ms (`3600000`) and check the wait's output for `"code":"timeout"` before reading the screen. A herdr matter, not a specdev bug; the `orchestrator` skill is to teach it (planned: [release-0-5-2](release-0-5-2.md), unit 10).

- **2026-11-22 — two sessions clashed on a shared stand.**
  - **What happened:** a tester restarted a headless run on its own; the run switched the stand's current project while another agent's pane was mid-build there, and that agent's job had to be cancelled by hand.
  - **Suggestion:** automatic two-session safety in the tool that owns the environment; one stand run at a time (a lock in its run script); workers never start stand runs unasked (planned: a `crew` skill rule, [release-0-5-2](release-0-5-2.md), unit 10).

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --no-default-features
- [x] cargo test
- [x] cargo test --all-features
- [x] cargo test --no-default-features
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check

## Learned

- For TUI flicker, capture the raw bytes under a pty with timestamps before guessing: the app logic was fine, the cause was how frames reached the terminal (1 KiB `Stdout` flushes, no synchronized update, idle redraws, clear on resize).

## Checkpoints

- 2026-11-24 — server-backed e2e tests are gated on the service feature; cargo test --no-default-features passes
- 2026-11-24 — tui: Enter or c on a ^^^/&&& block follows up on the block above, and the new remark lands after the last answer (confirmed live)
- 2026-11-24 — root package is the CLI; skill sources folded into skills/<name>/ as installed; no symlinks in the crate
- 2026-11-24 — tui draws each frame once, buffered and as a synchronized update, and only when something changed; no blink on first load (confirmed live)
- 2026-11-22 — ws up retries agent.start while herdr reports agent_pane_busy (fish passes 3/3); an error during ws up starts on a fresh line

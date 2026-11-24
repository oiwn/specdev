# Track: release bugs

## Goal

Collect the bugs that must be fixed before the next release in one place, then fix them unit by unit. **Not started:** bugs are only recorded for now; fixing and testing come later, when the operator says so.

## State

- Both bugs from the phase 0 trial are fixed and passed the stand tests (2026-11-22, release 0.5.2). New bugs go here as new units.
- 2026-11-24: recorded the TUI `&&&` follow-up bug; it waits for the ratatui → realm refactor.
- 2026-11-24: 0048 refactor done; recorded "tui blinks twice on first load", for 2026-11-25.
- 2026-11-24: recorded notes on the skill source layout (symlinks in `crates/cli`, flat `skills/` + `references/` at the root); not scheduled.
- 2026-11-24: "tui blinks twice": cause found by pty capture (chunked, unsynchronized frames, idle writes, clear on resize); fix in, checks pass, the operator confirmed live: no blink. Done.
- 2026-11-24: skill sources: the root package is now the CLI, the skills are folded into `skills/<name>/`, the symlinks are gone; checks pass. Done.
- 2026-11-24: two agent friction logs folded into `## Agent friction` (seven entries, logged only).

## Decisions

- **One unit per bug.** Each unit names the evidence and the test that would have caught it; its Plan is written when it becomes current.
- New bugs go here as new units. Bugs that are part of an open task (for example the website check in [0047](../tasks/0047-website-pages-deploy.md)) stay with that task.

## Units

### ws up agent start races the pane shell

**Goal:** `specdev ws up` starts every agent in a fish-shell pane without `agent_pane_busy`.

- **Evidence:** on the `task_0052` stand, `ws up` failed 5 of 5 at the first agent with `error: crew/s-orch: herdr: agent_pane_busy: agent target pane w1:p2 is not an available shell`. The pane showed an idle shell seconds later, and a manual `herdr agent start` into it succeeded. It passed with `SHELL=/bin/zsh`.
- **Cause (likely):** `build` calls `agent.start` right after `layout.apply`, before a slow shell (fish) reaches its prompt.
- **Direction:** before each `agent.start`, wait until the pane's shell is idle (`pane.process_info`: `foreground_process_group_id == shell_pid`), with a timeout and a clear error. Code: `crates/cli/src/ws/up.rs` (`build`).

#### Findings

- `Client::pane_process_info` and `ProcessInfo::at_shell` already existed in `crates/herdr` (their seam is the documented starting point in `specs/herdr.md`), so no client change was needed.
- `build` now polls the pane every 100 ms before each `agent.start` and gives up after 10 s with an `Error::Herdr` naming the tab, the agent, and the pane; a failing `pane.process_info` is reported at once instead of retried. The wait only covers agents, not the `pane.send_input` commands, which herdr types into the pane anyway.
- `wait_for_shell` takes the sleep as a parameter, so unit tests cover ready-at-once, busy-then-ready (the fish case), timeout, and error without sleeping. Not yet retried on a real fish-shell `ws up`.
- **Fix round:** `build` now retries `agent.start` itself while herdr answers `agent_pane_busy`, every 200 ms up to the same 10 s cap, and keeps the tab/agent/pane error at the end; the pid poll and `wait_for_shell` are gone, since `process_info` passes too early. Any other answer (success or another herdr error) ends the retries at once.
- `start_when_ready` takes the start attempt and the sleep as parameters, so unit tests cover accepted at once, busy twice then accepted, busy until the cap (never sleeping past it), and a non-busy error stopping the retries — no test sleeps. Not yet retried on a real fish-shell `ws up`.

#### Test report

- **Round 1 failed (for the record):** fish 3 of 3 at the first agent with `agent_pane_busy`; `/bin/zsh` passed.
- **PASS with fish, 3 of 3:** stand `fishrace2` (session renamed, two opencode agents, `SHELL=fish`), `ws up --no-attach` exited 0 in 4.11 s, 3.96 s, and 4.08 s, both agents `ready (idle)` each time; `ws down` between runs.
- **The retry is what carried it:** herdr's session log shows runs 2 and 3 each got `outcome="error"` on the first `agent.start` and a success 204 ms later (one 200 ms pause); run 1 and the zsh control had no retry. The race is still real; the retry now absorbs it.
- **PASS with `/bin/zsh`** (control): fresh server with `SHELL=/bin/zsh`, 4.04 s, both agents `ready (idle)`, no repeated `agent.start` in the log.

### ws up error lands on an open wait line

**Goal:** an error during `ws up` starts on its own line.

- **Evidence:** review of [0052](../tasks/done/0052-ws-up-progress.md): if `start_server` or a settle wait fails while a live wait line is on screen (no trailing newline), the error goes to stderr right after it, on the same line.
- **Direction:** end the open line (newline or clear) before returning an error from live mode. Code: `crates/cli/src/ws/progress.rs`, `crates/cli/src/ws/up.rs`. Cosmetic.

#### Findings

- `Progress::end_line` clears an open wait line (`\r` plus the ANSI clear-line) and writes a newline; `run` calls it whenever the new `setup` helper fails, so the error starts at column 0 of a fresh line.
- The connect/start, existing-workspace, and build steps moved out of `run` into `setup` so the single error path can end the line; `run` keeps the report, the attach line, and the `exec`.
- Unit tests cover an open wait line and a closed one, in live and non-live mode; the steps and the report are unchanged.

#### Test report

- **PASS:** a forced `start_server` failure (`SPECDEV_HERDR_BIN=/usr/bin/false`, fresh session, under a pty so live mode is on) exits 1. The bytes before `error:` are `0d 1b 5b 32 4b 0d 0a`, so the half-drawn wait line is erased and the error starts at column 0 of a new line.
- Only a TTY exercises this: piped output never opens a wait line.

### tui can't follow up on an `&&&` answer

**Goal:** in `specdev tui`, Enter on a selected `&&&` answer opens the composer for a follow-up `^^^`, placed after that answer.

- **When:** after the ratatui → realm refactor of the TUI (operator, 2026-11-24), unit 11 of [release-0-5-2](release-0-5-2.md).
- **Evidence:** `specs/tracks/release-0-5-2.md`, unit 5: the operator selected the `&&&` paragraph under the `^^^ we'll don't have hosted Jev model` remark and pressed Enter, and nothing happened.
- **Cause (likely):** a standalone `&&&` paragraph is a marker block, read-only with `READ_ONLY_MARKER` ("remarks attach to content, not to markers", `crates/cli/src/tui/doc.rs`, `block_rules`). `start_compose` (`crates/cli/src/tui/mod.rs`) finds no open remark there, because `remarks_of` maps only a `^^^` block to its remark, not a `&&&` block. It then hits `!block.commentable` and only sets the notice. Whether that notice was visible isn't checked. The follow-up works only from the content block above (`c_reopens_an_open_remark_and_follows_up_after_an_answer` covers the list-item case).
- **Direction:** treat a `^^^`/`&&&` marker block as part of the target it belongs to, the content block above it. Enter or `c` on it then composes for that target, and the follow-up lands after the last marker. Add a test for a paragraph target with a block-level `&&&`.

### tui blinks twice on first load

**Goal:** `specdev tui` draws its first screen once, with no visible flicker, and redraws only when something changed (a key, a resize, a file changed on disk).

- **When:** 2026-11-25, on the tui-realm code from 0048.
- **Evidence:** the operator, 2026-11-24, after the 0048 cut-over: on first load the screen blinks twice. Not yet checked whether the old ratatui `App` did the same.
- **Cause:** unknown. Candidates to check:
  - a full clear and redraw after the first preview;
  - the first mtime/size poll seeing the file as changed and reloading it;
  - a redraw on every poll or tick instead of only on change;
  - terminal init (alternate screen and clear) followed by an extra `terminal.clear()`;
  - a startup resize event.
- **Direction:**
  - count draws at startup (a debug counter or log) and find which event causes each extra draw;
  - redraw only when a `Msg` was applied, on a resize, or after a reload;
  - make sure the first poll doesn't treat the file it just opened as changed;
  - a test: `Model` from start to its first idle draws once, with no reload notice.
- **Check live:** the tester watches startup on the stand pane (`herdr pane read` right after the start), and the operator confirms by eye.

#### Findings

- A pty capture of startup (python `pty`, 100×30, timestamped reads) shows that the app draws **one** frame. There is no clear, no second frame, and no reload on the first poll. The app logic was not drawing twice.
- What did reach the terminal:
  - The frame went through ratatui's default `CrosstermBackend::new(stdout())`. Std's `Stdout` flushes every 1 KiB, so the frame went out as eight writes with no synchronized-output markers, and a terminal could repaint it half-drawn.
  - Every 250 ms poll wrote 25 bytes even when idle (style reset plus `\e[?25l`).
  - A resize does `\e[2J` and a full redraw (ratatui's autoresize). A pane that settles its size just after start, likely under herdr, gets a second blink this way.
- The pre-0048 ratatui binary (`~/.cargo/bin/specdev`, 2026-11-22) gives the same byte pattern, so this is not a regression from 0048.
- **Fix** (`crates/cli/src/tui/app.rs`):
  - `run` keeps `ratatui::init()` for raw mode, the alternate screen, and the panic hook, but draws through `Term`, a terminal on `BufWriter<Stdout>` (256 KiB).
  - `draw_frame` wraps each frame in `BeginSynchronizedUpdate` / `EndSynchronizedUpdate` (mode 2026), so the clear and redraw after a resize show as one step too.
  - `event_loop` draws only when dirty: at start, after an event, or when `tick()` (now returns `bool`, like `reload_doc`) reloaded something.
- Tests:
  - `a_fresh_model_ticks_without_change` checks that the first tick returns false with no notice.
  - The reload test now checks `tick()` returns true on a change and on a vanished file, and false when idle.
- Re-capture after the fix: the frame sits between `?2026h` and `?2026l`, idle polls write nothing, and the resize's `\e[2J` falls inside the synchronized update.

#### Test report

- **PASS (live, 2026-11-24):** the operator started `specdev tui` and confirmed by eye: no blink on first load.

### skill sources: symlinks in crates/cli and a flat root layout

**Goal:** the bundled skill sources live in one clear place, with no symlinks inside the `specdev` crate.

- **When:** recorded as notes, then done the same day (operator, 2026-11-24).
- **Evidence:**
  - `crates/cli/skills -> ../../skills` and `crates/cli/references -> ../../references` are symlinks, kept so `include_str!("../skills/SKILL.md")` and `include_str!("../references/*.md")` in `crates/cli/src/skill.rs` resolve from the crate.
  - At the repo root, `skills/` mixes the main specdev skill (`skills/SKILL.md`) with sub-skills in folders (`code-health`, `crew`, `decide`, `orchestrator`, `workspace`), and `references/` (`cli.md`, `config.md`, `examples.md`) sits beside it, though it belongs to the specdev skill only.
  - The installed copy in `.agents/skills/` already uses the folded layout: one folder per skill (`specdev/`, `crew/`, …), each with its own `SKILL.md` and references.
- **Questions to think through:**
  - why symlinks: does `cargo publish` package them correctly (it copies the target files), and is there a simpler way, such as keeping the sources inside `crates/cli` directly?
  - fold the sources into the same layout as `.agents/skills/`: `skills/specdev/SKILL.md` plus `skills/specdev/references/`, one folder per skill.
  - what else points at the current paths: `include_str!` in `skill.rs`, AGENTS.md (Gotchas), `specs/overview.md`, docs, and `specdev skill check`.
- **Decision (operator, 2026-11-24):** the root package is the CLI. Rejected: sources in `.agents/` (still needs a symlink from the crate, and symposium and `skill install` write into that folder), and merging CLI and server (the split keeps the std-only CLI slim if a database such as SurrealDB, 46 MB, comes back to the server).

#### Findings

- The symlinks came with the workspace split (`9ee21d4`, 2026-11-13): the CLI moved to `crates/cli` while the sources stayed at the root, and `cargo publish` only packages files inside the package directory. They did package correctly (cargo copies the targets); the cost was readability.
- The flat layout came from the single-crate repo (`skills/SKILL.md` since 2026-04-30). Symposium copied the crate's whole `skills/` folder as one skill, so `.agents/skills/specdev/` held the sub-skills nested and no `references/`: the three `skill-stale` warnings in `specdev check`.
- **Done:**
  - `crates/cli/{src,tests}` moved to the root (`git mv`). The root `Cargo.toml` is the `specdev` package plus the workspace (`members` api, herdr, server; `default-members = ["."]`), with an anchored `include` (`/src/**`, `/tests/**`, `/skills/**`, `/README.md`, `/CHANGELOG.md`). A bare `README.md` pattern also matched `website/README.md`.
  - The skills are folded into the install layout: `skills/specdev/SKILL.md`, `skills/specdev/references/*.md`, and `skills/<name>/SKILL.md`. The symlinks and the root `references/` are gone, and the `include_str!` paths in `src/skill.rs` changed to match.
  - The publish workflow reads the CLI version from the root `Cargo.toml` (`specdev:.`) and triggers on it too.
  - Paths updated in README, `docs/commands.md`, `docs/configuration.md`, `docs/getting-started.md`, the website templates, the justfile, AGENTS.md, `specs/overview.md`, `specs/binaries.md`, `specs/ctx.md`, and `specs/tracks/specdev-service.md`. Done tasks, logs, and past findings keep the old paths as history.
  - The open task scopes (0015, 0016, 0045, 0048) were moved through `specdev task scope`.

#### Test report

- **PASS:** `cargo fmt --check`, `cargo build`, `cargo build --no-default-features`, `cargo test` and `cargo test --workspace --all-features` (all suites green), and `cargo clippy` both ways with `-D warnings`.
- **PASS:** `cargo package -p specdev --list` ships `src/`, `tests/`, the nine skill files, `README.md`, and `CHANGELOG.md`, and nothing from `specs/`, `docs/`, or `website/`. `cargo publish --dry-run` stops at `specdev-api` not on crates.io, which is expected before the dependency is published.
- **PASS:** no symlinks left in tracked paths.
- **PASS:** `skill install --local` then `skill check`: all six skills up to date. `specdev check` has 0 errors and no `skill-stale` warnings.
- **PASS:** symposium's resync gives `.agents/skills/specdev/` with `SKILL.md` and `references/` and no nested sub-skills.
- **Noted:** `.claude/skills/specdev/skills/` (symposium's plugin) holds two hashed copies of each sub-skill. That's symposium's own output, not ours.
- **Noted:** 0048 is now 1089 words, over the 1000 limit, after the scope log lines.

## Agent friction

Friction with agents at work: this repo's crew (orch, coder, tester) and other projects' crews, with other projects reduced to the general lesson. Wasted turns, rule misreads, scope slips, and agents misreading their tools or each other. **Log first, fix later:** every so often the operator and orch pick a few entries and turn them into a rule, a skill change, or a specdev change; those get marked **fixed** with where the fix went. Entry format: date and a short title; what happened; evidence; cause, if known; suggestion.

- **2026-11-24 — coder researched its own edit tool instead of doing the cut-over.**
  - **What happened:** on the 0048 cut-over (delete the old `App` and `render.rs`, shrink `tui.rs`), the coder started probing how its edit tool behaves on large deletions. Its plan: "each edit replaces a region plus the first line of the next region with just that line". That's token spend unrelated to the task.
  - **Evidence:** coder pane, 0048 cut-over turn: "The edit tool can't reach files outside the repo, so I'll skip the probe and structure every deletion so the replacement is never empty".
  - **Cause:** orch's prompt said "use the edit tool only, no sed/head", after the coder had admitted to `sed`/`head` slips in the previous round. For a cut-over that removes about 2,000 lines, that rule pushed it into piecemeal deletions. The `AGENTS.md` rule ("patch/edit tools, not ad-hoc scripts") doesn't say whether whole-file operations are allowed.
  - **Fix in the moment:** orch allowed `git rm` for the whole file and a full rewrite of `tui.rs` with the write tool; the cut-over then finished in about 8 minutes.
  - **Suggestion:** `AGENTS.md` Working rules: "Deleting a file (`git rm`) or rewriting it whole with the write tool is fine; sed/python scripts are not." Orch prompts state the allowed tools for big structural changes up front. A worker that starts researching its own tooling stops and asks.

- **2026-11-23 — the orchestrator skipped delegation.**
  - **What happened:** a screenshot review (8 page captures plus HTML checks) was done by orch alone, although the plan had the tester free. The worker models' vision ability was unknown, there was no task file to report into, and resetting an opencode worker costs manual steps.
  - **Suggestion:** record each agent's model and abilities (vision, browse, paid API) in `.ws.ron` once specdev supports it (proposal in [specdev_proposals.md](../specdev_proposals.md)); until then, in the project's docs. Hand visual review to a vision-capable agent (planned: the `orchestrator` skill delegates by ability, [release-0-5-2](release-0-5-2.md), unit 10).

- **2026-11-23 — a page capture was trusted over the page.**
  - **What happened:** an agent judging pages through captures reported "no grid" and "future date". The grid was below the 4,000 px capture, and the date was today's. The vision model also missed real defects on the same pages: leaked plan-intent paragraphs and unfilled placeholders.
  - **Suggestion:**
    - give vision today's date and tell it the capture is truncated;
    - offer full-page or block-targeted captures;
    - always pair vision with HTML checks.

- **2026-11-23 — an agent under test is a subject, not crew.**
  - **What happened:** a sandboxed opencode agent that orch drives like a worker has no repo and must not load the crew skills, so it isn't crew. Its reports exist only in pane scrollback (`herdr agent read`).
  - **Suggestion:** treat it as a `subject` role (proposal in [specdev_proposals.md](../specdev_proposals.md)). Have it end with a fenced report block the orchestrator can extract, as the headless runner already does with the judge's json.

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
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check

## Learned

- For TUI flicker, capture the raw bytes under a pty with timestamps before guessing: the app logic was fine, the cause was how frames reached the terminal (1 KiB `Stdout` flushes, no synchronized update, idle redraws, clear on resize).

## Checkpoints

- 2026-11-24 — root package is the CLI; skill sources folded into skills/<name>/ as installed; no symlinks in the crate
- 2026-11-24 — tui draws each frame once, buffered and as a synchronized update, and only when something changed; no blink on first load (confirmed live)
- 2026-11-22 — ws up retries agent.start while herdr reports agent_pane_busy (fish passes 3/3); an error during ws up starts on a fresh line

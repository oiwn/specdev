# Track: release 0.5.2

## Goal

Ship specdev 0.5.2 and specdev-server 0.3.0 in one batch:

- decisions move from local TinyJev to hosted Jev on OpenRouter;
- the open release bugs and UI fixes are fixed;
- docs and the website match;
- the workspace lifecycle and skill updates work cleanly;
- the orchestrator skill teaches the crew protocol and how a project sets up its own crew; the crew skill becomes a role-free worker protocol.

Publishing and tagging are the operator's.

## State

- 2026-11-22: units 1 to 5b are implemented and tested by the crew. Versions are bumped (CLI 0.5.2, server 0.3.0, api 0.2.0; herdr stays 0.1.0, unpublished) and `CHANGELOG.md` has the bugs and UI-fixes checkpoints.
- 2026-11-23: units 7 to 9 were added after the local install showed stale skills and a `ws up` error. The merge to `main` waits for them.
- 2026-11-24: units 9 and 10 were rewritten after the crew discussion (see Decisions); 0.5.2 keeps going until the operator is satisfied. Unit 11 (TUI refactor to realm, then the `&&&` follow-up bug) was added the same day.
- 2026-11-24: batch from the operator's answers:
  - the coder fixes the TUI `&&&` follow-up (unit 11);
  - the tester builds `skill update` (unit 7);
  - unit 9 is cut down to pass-through, and the TUI refactor 0048 is closed;
  - unit 8 is later, and unit 10 needs research first.
- 2026-11-24, batch result:
  - **Unit 7 done:** `skill update`, reviewed, full checks green, live run passed.
  - **Unit 11's `&&&` fix is in** (release-bugs) and waits for the operator's live check.
  - **Follow-ups from the tester:**
    - the `skill-stale` warning in `specdev check` still says `skill install --local`;
    - `AGENTS.md`, `README.md`, `docs/getting-started.md`, and the website mention only `skill install`;
    - `cargo test --no-default-features` fails five `service` e2e tests, an older issue.
- 2026-11-24, the operator checked: the TUI `&&&` follow-up works live (unit 11 closed); `e`/`d` on markers stay as they are. The tester then did unit 7b (the `.agents/.gitignore` exceptions, the `skill-stale` text, and the `skill update` docs) and the `--no-default-features` bug; both are reviewed and checkpointed.
- **Left for the operator:**
  - merge to `main`, which deploys the site (0047 Plan 5 and 6) and runs the Release workflow, which publishes and tags;
  - `cargo install --path .` (the CLI is the root package since 2026-11-24) and `cargo install --path crates/server`, then `specdev skill install --local`.

## Decisions

- **No local inference.** specdev-server drops candle, tokenizers, hf-hub, Metal, and the model download. `specdev decide` goes to hosted Jev through the server.
- **Key from `.env` for now:** specdev-server loads it with `dotenvy` at startup, from its working directory (where `specdev service start` ran). Only the server holds the key; agents never see it. A user-level settings home is on the roadmap ("Settings home").
- **Out of scope:** 0011 nix flake (stays a draft), 0012 Homebrew tap (not needed yet; the operator installs from cargo), 0015 and 0016 (they need a Jev eval first), 0045 and 0048 (TUI work).
- **No ceremony:** small items are units here; only multi-step work gets a task file. Units that live in other tracks or tasks are linked, not copied.
- **`ws down` closes everything** (2026-11-23): the agents, then the workspace, then the herdr server, so herdr has nothing to restore as bare shells.
- **specdev sets up the workspace; it doesn't drive it** (2026-11-24, rule in `AGENTS.md`). No commands wrap herdr's agent operations; the orchestrator calls `herdr` directly, and the `orchestrator` skill teaches how.
- **The crew is the project's business** (2026-11-24). specdev doesn't manage crew roles, role skills, models, or extra agents (stands, subjects); the orchestrator sets them up per project. specdev adds no roster fields to `.ws.ron`: an agent's prompt, model, and permissions are preloaded through the existing `env` and `args` (for example an opencode config or agent file per pane).
- **Keep `.ws.ron` in RON** (2026-11-24). A layout is a tree, which TOML writes badly. `.ws.ron` stays the optional workspace file; `specdev.toml` stays the specdev contract.
- **Managed skills are protocol only** (2026-11-24). `orchestrator`: what specdev is, how a crew works, what the orchestrator can do with herdr, and how to set up a project's crew. `crew`: a role-free worker protocol, to be expanded as we learn.
- **Out of scope from `specs/specdev_proposals.md`:** roster fields (role, does, can, model, skills), `ws reset`, `specdev report`, LOCAL.md overlays. `ws apply` goes to the roadmap.
- **Crew:** coder implements, tester checks on stands and with real use, the orchestrator reviews, runs Acceptance, and adds a checkpoint per unit.

## Units

### 1. Cloud Jev (new task 0056, coder + tester)

Draft after operator remarks. Scope:

- **Probe first:** one real call to the Jev endpoint on OpenRouter. Record the request and response shape and `usage.cost`, and compare them with `DecideRequest {state, questions}` and `DecideResponse {answers}` in `crates/api/src/v1.rs`.
- **Server** (`crates/server`):
  - remove `decide.rs`'s local model, `prepare`, `SPECDEV_SERVER_PRELOAD`, and the candle, tokenizers, hf-hub and Metal deps;
  - add a `Decider` trait (`specs/swarm.md`, Backends) with an OpenRouter implementation and a pinned model;
  - keep the bounded worker queue as the rate guard;
  - log `usage.cost`;
  - a missing key gives a `decider_unconfigured` error, and `/v1/status` says whether a decider is configured.
- **CLI:** `specdev decide` keeps its surface if the shapes map.
- **Principle text:** `AGENTS.md`, `specs/factory.md`, `specs/binaries.md`, `specs/overview.md` (Architecture, Dependencies), and `specs/swarm.md` phase 4. The decide skill and `docs/server.md` too.
- Bump specdev-server to 0.3.0: `prepare` and the model env vars are removed.

### 2. `.env` ignored (orchestrator)

Done 2026-11-22. `.env` is ignored now; `d5edaab` added the line.

&&& It wasn't a false alarm. Before `d5edaab`, `.gitignore` had no `.env` line, and there's no global excludes file (`core.excludesfile` is unset, and there's no `~/.config/git/ignore`), so a `.env` in the repo would have shown up as untracked. That commit includes the line I added, so it's fixed.

### 3. Release bugs (link)

Both units of [release-bugs](release-bugs.md): the fish-shell `agent_pane_busy` race in `ws up`, and an error landing on an open wait line.

### 4. UI fixes (link)

[ui-fixes](ui-fixes.md): close unit 1 (`skill check` output) after the operator looks at it; unit 2 is the `skill install` report (installed, updated, or unchanged). The operator looked on 2026-11-24 ("skill check looks as expected"), so unit 1 is closed.

### 5. Website and docs (link: [0047](../tasks/0047-website-pages-deploy.md))

Its plan, plus hosted Jev (key setup, no `prepare`), `ws up|down|status`, the crew skills, and the new `skill check` and `skill install` output. The operator deploys from `main`.

^^^ hmmm unable to add remak after agent response (&&&)

&&& Fixed 2026-11-24 (release-bugs checkpoint): Enter or `c` on an answer opens the composer for the paragraph above, and the new remark lands after the last answer.

^^^ we'll don't have hosted Jev model

&&& Noted: the site and docs drop hosted Jev from unit 5's scope. One question: unit 1 and Acceptance record a live `specdev decide` against OpenRouter. Does this mean Jev isn't public yet, so docs shouldn't advertise `decide` at all, or only that key setup shouldn't be described?

### 5b. Release workflow for the workspace (coder)

`publish.yml` still reads `version` from the root `Cargo.toml` (workspace only now) and triggers only on that file, so it won't detect 0.5.2. Make it:

- trigger on `crates/*/Cargo.toml`;
- publish each crate whose version isn't on crates.io yet, in dependency order (`specdev-api`, `specdev-herdr`, `specdev-server`, `specdev`);
- tag from the CLI version.

#### Findings

- `publish.yml` now triggers on `crates/*/Cargo.toml`, reads each version from its own manifest, and gates `test` on a `pending` output: true when any of the four versions returns non-200 from the crates.io API. Locally all four current versions (api 0.2.0, herdr 0.1.0, server 0.3.0, cli 0.5.2) return 404, so the next run will call the new path.
- The publish job walks `specdev-api`, `specdev-herdr`, `specdev-server`, `specdev`, skipping versions already on crates.io, running `cargo publish -p <crate> --locked --dry-run` then `--locked`. A stubbed run produced exactly that order with herdr and cli skipped.
- A dependent crate's dry-run fails until its dependency's new version reaches the sparse index, so each publish is followed by an `index.crates.io` poll (36 × 10 s). `actionlint` (Docker image) passes; the tag and GitHub release still come from the CLI version.

### 6. Release prep (orchestrator)

- Versions: CLI 0.5.2, specdev-server 0.3.0; api and herdr only if they changed.
- `CHANGELOG.md`, `README.md`.
- `cargo publish --dry-run` for every crate.
- Install both binaries and the skills, then `specdev skill check`, `specdev service start`, and one live `specdev decide`.

### 7. `specdev skill update` (coder)

`skill check` reports stale skills, but the only fix is typing `skill install --local` by hand.

**Scope (operator, 2026-11-24):** only specdev's own bundled skills (the `SKILLS` table in `src/skill.rs`: specdev, decide, code-health, orchestrator, crew, workspace). Never touch other skills in the same folder (vendor skills, symposium's copies).

- [x] add `specdev skill update`: it updates only the scopes that are already installed (global `~/.agents/skills` and/or local `.agents/skills`, found as `check` finds them), says "not installed, skipped" for the rest, and reuses `install_skill_to` and `render_install` (`src/skill.rs`)
- [x] `skill check`'s hint becomes `run: specdev skill update`
- [x] tests: inline (skips a missing scope, updates a stale one, a second run reports unchanged) and end to end in `tests/cli.rs` (`HOME` in a tempdir)
- [x] docs: `docs/commands.md`, `skills/specdev/references/cli.md`, and the specdev skill's command list if it names `skill install` (the orchestrator writes `CHANGELOG.md`)

#### Findings

- **Behavior:** `specdev skill update` takes no flag. A scope is installed when any bundled skill has a `SKILL.md` there (as `check` decides) and then gets every bundled skill, so one missing there reports `installed`; any other scope prints `not installed, skipped`. Only the `SKILLS` table is walked: in a sandbox copy of this repo's `.agents/skills` (sync copies under other names, a vendor skill with a stale stamp, sync files inside `specdev/`), the checksums of all of those were identical before and after.
- **Output:** the rows come from `render_install`'s renderer, with one column layout measured across both scopes so change counts line up; a skipped scope is `check`'s dim collapsed line plus `, skipped`. `skill check` now hints `run: specdev skill update`.
- **Verified:** `cargo test skill` (28), `cargo test --test cli skill` (6), and clippy pass with default features, `--no-default-features`, and `--all-features`; the full `cargo test` passes (366 unit, 67 e2e). New tests: inline `skill_update_plain_rendering`, `update_skips_a_missing_scope_and_updates_a_stale_one`, `update_leaves_skills_specdev_does_not_bundle_alone`; e2e `skill_update_skips_scopes_that_are_not_installed`, `skill_update_updates_stale_scopes`. The skill e2e tests hardcoded column padding and failed under `--no-default-features` before; they match rows through `squeezed` now. In a sandbox, an install made by the installed binary's older bundle reports `updated`, then all `unchanged`.
- **Open:** until the skills are reinstalled, the working-tree binary's `specdev check` warns `skill-stale` on `.agents/skills/specdev/references/cli.md` (the bundle changed). The `skill-stale` warning still says `skill install --local` (project scope only), and `AGENTS.md`, `README.md`, `docs/getting-started.md`, and the website still describe `skill install` alone (outside this unit's files). `update` overwrites like `install`, so an older binary would downgrade a skill stamped by a newer one. Five `service` e2e tests fail under `--no-default-features` (not gated on the feature; older than this unit).

### 7b. Locally installed skills stay visible to git (tester)

The operator, 2026-11-24: make sure `.agents/.gitignore` has exceptions for the skills specdev installs.

- **Evidence:** symposium writes a `.gitignore` containing `*` into a skill directory it creates, `.agents/` included, when it creates it (symposium 0.7 docs, `symposium-sync.md`, step 4). In `capp-rs` and `musictools-rs`, `.agents/.gitignore` is just `*`, so the `specdev` skill that `skill install --local` puts there is ignored. Other projects hand-wrote exceptions (`/*`, `!/.gitignore`, `!/skills/`). Symposium's own skill copies carry their own `*` `.gitignore`, so un-ignoring `skills/` doesn't drag them in.
- **Scope:** the local scope only, and only specdev's bundled skills (the `SKILLS` table). Leave the project's `.agents/.gitignore` alone when it doesn't exist or already lets the skills through. A root `.gitignore` that ignores `.agents/` as a whole (as this repo's does) can't be undone from inside, so leave it alone too.

- [x] `skill install --local` and `skill update` (local scope): when `.agents/.gitignore` exists and would ignore an installed bundled skill, add the exceptions in a marked block (`# BEGIN specdev` / `# END specdev`) that specdev owns and rewrites in place; everything else in the file stays byte for byte. The block must work after a bare `*` as well as after `/*` (with `*`, files inside a re-included folder match `*` again, so it needs `!/skills/<name>/**` too). Say so in the output in one line.
- [x] decide how "would ignore" is found: `git check-ignore` (reading git through the CLI is allowed) or the file's own patterns; say which and why in Findings
- [x] the `skill-stale` warning in `specdev check` says `specdev skill update` instead of `skill install --local`
- [x] tests: inline for the block (added after `*`, after `/*`, updated in place, left alone when not needed); end to end in `tests/cli.rs` with a git repo in a tempdir, checking `git check-ignore` on `.agents/skills/specdev/SKILL.md` before and after
- [x] docs: `docs/commands.md` (`skill install`), and `skill update` where only `skill install` is named today: `AGENTS.md` Gotchas, `README.md`, `docs/getting-started.md`, `website/templates/`

#### Findings

- **"Would ignore" is git's answer, not the file's patterns.** `skill install --local` and `skill update` run `git check-ignore --no-index -v -z --stdin` on every installed file and count a path only when `.agents/.gitignore` itself decided it with a pattern that isn't a negation. Git applies the user's own rules, parent, nested, and global files included, so a root `.gitignore` that ignores `.agents/` answers for itself and the project's file stays untouched; a matcher of our own couldn't see that file and would have to re-implement git's rules. No git or no repository means nothing to do.
- **The block** is `!/skills/`, then `!/skills/<name>/` and `!/skills/<name>/**` for each bundled skill. In a probe it made the skills visible after each of `*`, `/*`, `skills/`, `**`, `*.md`, `**/SKILL.md`, and `/skills/*/`. It is appended after the last line, or replaced between its markers when a block is already there; every other byte and the file's line ending stay as they were.
- **Tests:** inline `ignore_block_is_added_after_a_bare_star`, `ignore_block_is_added_after_a_slash_star`, `ignore_block_is_rewritten_in_place`, `only_our_own_non_negated_patterns_count`; e2e `skill_install_local_unignores_skills_in_a_git_repo`, `skill_install_local_leaves_other_gitignores_alone`, `skill_update_rewrites_a_stale_block_in_place`, and `skill_stale_warns_from_check` for the new remedy. The e2e for a project inside a subdirectory of the repository caught two real bugs in matching git's answer (a trailing newline, then a dropped `/`).
- **Verified:** `cargo test skill` (32 unit, 9 e2e), `cargo test --test cli` (70), `cargo test --no-default-features` (343 unit, 61 e2e), `cargo test` and `--all-features` (370 unit, 70 e2e), `cargo clippy --all-targets -- -D warnings` with and without default features, `cargo fmt --check`, and `just site-check`. In a sandbox with the installed binary: the block is added with its one line (green on a terminal), a second install and an update say nothing, and this repo's layout (root ignores `.agents/`, no `.agents/.gitignore`) is left alone.
- **Open, needs a decision: a `.gitignore` inside a bundled skill's folder.** Symposium also writes its `*` into a skill folder it manages; this repo has one in `.agents/skills/specdev/`. Once `.agents/.gitignore` lets that folder through, the inner file decides again. In a sandbox with both, `decide` and `code-health` became visible, but `specdev/SKILL.md` and `references/cli.md` stayed ignored by `.agents/skills/specdev/.gitignore`, and the command still says "exceptions added". If `capp-rs` and `musictools-rs` have that inner file, their main skill stays out of git. Either leave it (today's behavior; the file is the plugin's), or let specdev add the same marked block to a `.gitignore` inside its own skill folder, for the files it installs only.
- **Smaller notes:** a line added after the block overrides it; specdev then says its block is current but a later line still ignores the skills, and doesn't move the block. After `/*`, letting `skills/` through also shows other skills there that carry no `.gitignore` of their own (as the hand-written exceptions in other projects already do); after `*`, they stay ignored. The local skill in this repo shows `skill-stale` until the skills are reinstalled.

#### Review (orch)

- Full Acceptance green (370 unit and 70 e2e; 343 and 61 under `--no-default-features`; clippy both ways). `skill update` on this repo: specdev `updated`; `.agents/` is ignored from the root `.gitignore`, so nothing was written, as intended.
- **The inner `.gitignore` question:** only symposium-managed copies have one (this repo's `.agents/skills/specdev/` carries the `.symposium` marker, because specdev is this workspace's own package). In capp-rs, musictools-rs, exodata, and toy-heaan-ckks, `skills/specdev/` has no inner `.gitignore`, so the block is enough there. Orch's recommendation: leave the inner file alone, since it belongs to symposium. The operator decides.

### 8. Workspace lifecycle (coder + tester)

`ws down` closes the workspace but leaves the herdr server running. When that server stops (TUI quit, reboot), herdr restores the layout as bare shells, and the next `ws up` fails: "workspace specdev exists but orch, coder, tester not running" (`src/ws/up.rs`, `setup`, `Existing::Stale`).

**Later, not in this batch (operator, 2026-11-24).**
- **The operator asked:** does `ws down` stop the server for other sessions?
- **No.** herdr runs one server per named session, each with its own socket (`~/.config/herdr/sessions/<name>/herdr.sock`; this repo's session is `specdev`). Stopping it never touches other sessions, and `ws down` would stop only its own session's server, and only when no other workspace is left in it.
- **More evidence (2026-11-24):**
  - after a restore, both opencode agents were running in their panes but without names, so `ws status` said "agent not running" and `herdr agent start` answered `agent_pane_busy`;
  - `herdr agent rename <pane> <name>` brought them back;
  - the coder's name was lost again after its `/new`.

- [ ] probe `server.stop` (herdr 0.9.5): does it return before the socket goes, and does a restored layout survive it; then add `server_stop()` to `crates/herdr/src/client.rs`
- [ ] `ws down`: send ctrl+c to each live agent and wait briefly (about 3 s) until it leaves `agent_list`, then `workspace_close`, then `server_stop`; keep the server and say so if the session holds other workspaces
- [ ] `ws up`: when it started the server itself and finds a stale workspace, that's a herdr restore with nothing live, so it closes it and builds fresh ("rebuilt restored workspace"); when the server was already running, keep today's error
- [ ] check whether herdr's session restore can be turned off for specdev sessions; note it in `specs/herdr.md` Gotchas
- [ ] tests: extend `existing_workspace_states`, plus the down sequence against the stubbed client
- [ ] tester, live: `ws up` → `ws down` (no server left) → `ws up` builds fresh; quit the herdr TUI → `ws up` rebuilds without an error
- [ ] docs: `specs/herdr.md` (Decisions), the `workspace` skill, `docs/`, the `DownReport` text

### 9. Preloading agents through `.ws.ron` (coder)

**Cut down to pass-through (operator, 2026-11-24): "keep it minimum… we can write the file so it just passes the required harness args; no need to parse them on the specdev side."**

- specdev passes an `Agent` leaf's `args` and `env` to herdr unchanged, and lets herdr judge `kind`. specdev does no probing, no `kind` validation, and no `ws status` additions.
- The project writes its own harness files (an opencode config or agent file, a claude settings file) and points `args`/`env` at them.
- [ ] docs: one preload example in the `workspace` skill (`args`/`env` pointing at a harness file), if it doesn't already say this

### 10. Orchestrator and crew skills (orchestrator)

**Needs research first (operator, 2026-11-24): important, to be researched after this batch.**

The managed skills teach the protocol; the project owns its crew. Sources: `specs/agent-workflow.md`, `specs/specdev_proposals.md`, `specs/herdr.md` (Gotchas).

- [ ] `orchestrator` skill:
  - what specdev is: specs and task files are the shared state, agents talk through files;
  - the crew model: one orchestrator per workspace as the hub, talking to the operator and owning specs, task state, and commits; workers do hands-on work;
  - what the orchestrator can do with herdr, each with its command: start or stop an agent, prompt, wait (timeouts in ms; check for `"code":"timeout"`), read the screen, send keys and answer dialogs, reset context (opencode: `/new` falls back to Plan mode, then `shift+tab`, verified from the footer), kill and restart a stuck agent;
  - setting up the project's crew: worker roles, role skills (for example `.agents/skills/crew-<role>/`) and per-agent preloads in `.ws.ron` (`env`/`args`, passed through as-is, unit 9); delegate by what each agent can do (model, vision) and record that in the project;
  - call temporary workspaces "scratch workspaces", not "stands", since projects use "stand" for their own things (theorb's verification stand)
- [ ] `crew` skill becomes a role-free worker protocol: work from the pointer prompt, stay in scope, report in the task file (track work: a `## Reports` section in the track), never start or restart long, paid, or shared-state runs unless asked, and on a failure report and stop
- [ ] `specs/specdev_proposals.md` and `specs/agent-workflow.md`: mark what landed, what was dropped, and why
- [ ] `skill check` reports both skills stale until reinstalled; `specdev skill update` brings them current (unit 7)

### 11. TUI refactor: ratatui → realm (coder)

Move `specdev tui` (`src/tui/`) from hand-rolled ratatui state and key handling to `tuirealm` (realm components and messages on top of ratatui). Multi-step, so it gets a task file when it starts.

- [x] a task file with the plan: component split (browser, doc view, composer, notice bar), what moves out of `tui/mod.rs`, and how the inline tests carry over
- [x] justify `tuirealm` in the task's Findings and add it to `specs/overview.md` (Dependencies)
- [x] same behavior as today: browse, read blocks, add, edit, and delete `^^^` remarks, drafts kept on Esc, read-only rules from `tui/doc.rs` ([0048](../tasks/done/0048-tui-realm-refactor.md), done 2026-11-24)
- [x] then fix the `&&&` follow-up bug on the new code (release-bugs checkpoint 2026-11-24, confirmed live by the operator)

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --no-default-features
- [x] cargo test
- [x] cargo test --all-features
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check
- [x] `cargo tree -p specdev-server` shows no candle, tokenizers, or hf-hub
- [x] one live `specdev decide` returns answers with a logged cost
- [x] `specdev skill update` on a stale install reports `updated`, then `unchanged` on a second run (orch, 2026-11-24, on this repo's `.agents/skills`: specdev and workspace `updated`, then all six `unchanged`)
- [ ] live: `ws up`, `ws down` (no herdr server left), `ws up` builds fresh
- [ ] live: quit the herdr TUI, then `ws up` rebuilds without an error
- [ ] a fresh orchestrator, given only the skills, can set up a worker and run one prompt, wait, read round with herdr

## Learned

## Checkpoints

- 2026-11-24 — skill install --local and skill update add a marked exceptions block to .agents/.gitignore when git would ignore the installed specdev skills; skill-stale points at skill update
- 2026-11-24 — specdev skill update refreshes specdev's bundled skills in every installed scope and skips the rest; skill check hints it
- 2026-11-22 — hosted Jev replaces local TinyJev in specdev-server 0.3.0 (no candle, key from .env, decider_unconfigured without it); docs and site updated; Release workflow publishes each crate in dependency order

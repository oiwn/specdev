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
- **Left for the operator:**
  - close 0056 (`task done` needs your approval string);
  - merge to `main`, which deploys the site (0047 Plan 5 and 6) and runs the Release workflow, which publishes and tags;
  - `cargo install --path crates/cli` and `cargo install --path crates/server`, then `specdev skill install --local`.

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

[ui-fixes](ui-fixes.md): close unit 1 (`skill check` output) after the operator looks at it; unit 2 is the `skill install` report (installed, updated, or unchanged).

### 5. Website and docs (link: [0047](../tasks/0047-website-pages-deploy.md))

Its plan, plus hosted Jev (key setup, no `prepare`), `ws up|down|status`, the crew skills, and the new `skill check` and `skill install` output. The operator deploys from `main`.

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

- [ ] add `specdev skill update`: it updates only the scopes that are already installed (global `~/.agents/skills` and/or local `.agents/skills`, found as `check` finds them), says "not installed, skipped" for the rest, and reuses `install_skill_to` and `render_install` (`crates/cli/src/skill.rs`)
- [ ] `skill check`'s hint becomes `run: specdev skill update`
- [ ] tests: inline (skips a missing scope, updates a stale one) and end to end in `crates/cli/tests/cli.rs`
- [ ] docs: `docs/commands.md`, the specdev skill's command list, `CHANGELOG.md`

### 8. Workspace lifecycle (coder + tester)

`ws down` closes the workspace but leaves the herdr server running. When that server stops (TUI quit, reboot), herdr restores the layout as bare shells, and the next `ws up` fails: "workspace specdev exists but orch, coder, tester not running" (`crates/cli/src/ws/up.rs`, `setup`, `Existing::Stale`).

- [ ] probe `server.stop` (herdr 0.9.5): does it return before the socket goes, and does a restored layout survive it; then add `server_stop()` to `crates/herdr/src/client.rs`
- [ ] `ws down`: send ctrl+c to each live agent and wait briefly (about 3 s) until it leaves `agent_list`, then `workspace_close`, then `server_stop`; keep the server and say so if the session holds other workspaces
- [ ] `ws up`: when it started the server itself and finds a stale workspace, that's a herdr restore with nothing live, so it closes it and builds fresh ("rebuilt restored workspace"); when the server was already running, keep today's error
- [ ] check whether herdr's session restore can be turned off for specdev sessions; note it in `specs/herdr.md` Gotchas
- [ ] tests: extend `existing_workspace_states`, plus the down sequence against the stubbed client
- [ ] tester, live: `ws up` → `ws down` (no server left) → `ws up` builds fresh; quit the herdr TUI → `ws up` rebuilds without an error
- [ ] docs: `specs/herdr.md` (Decisions), the `workspace` skill, `docs/`, the `DownReport` text

### 9. Preloading agents through `.ws.ron` (coder)

A project preloads each agent's prompt, model, and permissions through the `Agent` leaf's existing `env` and `args`; specdev adds no fields. This unit proves that works for opencode and that the file is strict.

- [ ] probe opencode (TUI started by herdr): does `env: { "OPENCODE_CONFIG": "<file>" }` and/or `args: ["--agent", "<name>"]` (agent file in `.opencode/agent/`) set the prompt, model, permissions, and Build mode at start; record what works in Findings
- [ ] `kind` must be `opencode` or `claude`; any other value is a `.ws.ron` error
- [ ] test that an unknown `Agent` field (e.g. `command:`) is rejected, since theorb saw one silently dropped in 0.5.2
- [ ] `ws status` shows each agent's kind and herdr state
- [ ] docs: the `workspace` skill gets a preload example from the probe; `specs/herdr.md` (Session file)

### 10. Orchestrator and crew skills (orchestrator)

The managed skills teach the protocol; the project owns its crew. Sources: `specs/agent-workflow.md`, `specs/specdev_proposals.md`, `specs/herdr.md` (Gotchas).

- [ ] `orchestrator` skill:
  - what specdev is: specs and task files are the shared state, agents talk through files;
  - the crew model: one orchestrator per workspace as the hub, talking to the operator and owning specs, task state, and commits; workers do hands-on work;
  - what the orchestrator can do with herdr, each with its command: start or stop an agent, prompt, wait (timeouts in ms; check for `"code":"timeout"`), read the screen, send keys and answer dialogs, reset context (opencode: `/new` falls back to Plan mode, then `shift+tab`, verified from the footer), kill and restart a stuck agent;
  - setting up the project's crew: worker roles, role skills (for example `.agents/skills/crew-<role>/`) and per-agent preloads in `.ws.ron` (`env`/`args`, from unit 9); delegate by what each agent can do (model, vision) and record that in the project;
  - call temporary workspaces "scratch workspaces", not "stands", since projects use "stand" for their own things (theorb's verification stand)
- [ ] `crew` skill becomes a role-free worker protocol: work from the pointer prompt, stay in scope, report in the task file (track work: a `## Reports` section in the track), never start or restart long, paid, or shared-state runs unless asked, and on a failure report and stop
- [ ] `specs/specdev_proposals.md` and `specs/agent-workflow.md`: mark what landed, what was dropped, and why
- [ ] `skill check` reports both skills stale until reinstalled; `specdev skill update` brings them current (unit 7)

### 11. TUI refactor: ratatui → realm (coder)

Move `specdev tui` (`crates/cli/src/tui/`) from hand-rolled ratatui state and key handling to `tuirealm` (realm components and messages on top of ratatui). Multi-step, so it gets a task file when it starts.

- [ ] a task file with the plan: component split (browser, doc view, composer, notice bar), what moves out of `tui/mod.rs`, and how the inline tests carry over
- [ ] justify `tuirealm` in the task's Findings and add it to `specs/overview.md` (Dependencies)
- [ ] same behavior as today: browse, read blocks, add, edit, and delete `^^^` remarks, drafts kept on Esc, read-only rules from `tui/doc.rs`
- [ ] then fix the `&&&` follow-up bug on the new code ([release-bugs](release-bugs.md), "tui can't follow up on an `&&&` answer")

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
- [ ] `specdev skill update` on a stale install reports `updated`, then `unchanged` on a second run
- [ ] live: `ws up`, `ws down` (no herdr server left), `ws up` builds fresh
- [ ] live: quit the herdr TUI, then `ws up` rebuilds without an error
- [ ] an opencode worker started by `ws up` comes up with its preloaded prompt and model and in Build mode, using only `env`/`args`
- [ ] a `.ws.ron` with an unknown `Agent` field or an unknown `kind` fails `ws status`
- [ ] a fresh orchestrator, given only the skills, can set up a worker and run one prompt, wait, read round with herdr

## Learned

## Checkpoints

- 2026-11-22 — hosted Jev replaces local TinyJev in specdev-server 0.3.0 (no candle, key from .env, decider_unconfigured without it); docs and site updated; Release workflow publishes each crate in dependency order

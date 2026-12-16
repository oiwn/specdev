# Track: release 0.5.2

## Goal

Ship specdev 0.5.2, specdev-server 0.3.0 and specdev-api 0.2.0 after a few days of real use and polish, with an easy install (cargo and a Nix flake) and docs and a website that match. Publishing and tagging are the operator's.

Sibling tracks: `ui.md` (TUI and CLI output, spec `specs/tui.md`) and `workflow.md` (store, pipeline, agent workflow). This track holds what ships and how.

## State

- Built and in daily use (2026-11-22 to 2026-11-30, details in `CHANGELOG.md`):
  - hosted Jev through the server instead of local TinyJev (no candle; key in `.env`);
  - tasks in SurrealDB, on the operator's Raspberry Pi (LAN endpoint, about 9 ms per call; moved from SurrealDB Cloud by `specdev service export|import`);
  - projects by slug, task slugs, cross-project mail, no API versioning (`specdev_api::routes`);
  - the TUI on stored tasks: remark threads, instant writes with a queue, scroll margin, `● <id> <slug>` rows with status colors, done tasks apart;
  - `service health` names the store and the decider; skill install and update reports; `ws up|down|status`.
- Versions are bumped; none of the four crates is on crates.io yet. Most of it is uncommitted on `dev` (the operator commits).
- Backups: `~/.specdev/backups/cloud-2026-11-29.json`, `~/.specdev/backups/pi-2026-11-30.json`.
- Tracks merged 2026-11-30: `release-0-5-2`, `release-checklist`, `release-bugs` and `specdev-service` went into this file; the open Markdown tasks 0011, 0012 and 0047 became units here, 0045 went to `ui.md`, 0015 and 0016 to `specs/ideas.md` ("Jev ranks the open tasks").

## Decisions

- **Polish before release** (operator, 2026-11-30): a few days of real use first; the release is frozen when the operator says so.
- **No API versioning:** routes have no `/v1`; the CLI and server are released together.
- **No local inference;** `specdev decide` goes to hosted Jev through the server, which alone holds the key. Docs describe it as experimental and advisory (operator 2026-11-24: "we don't have a hosted Jev model" to advertise).
- **Credentials** live in `~/.specdev/.env`; a `.env` in the folder the server starts from wins, so start it from `~` (or keep no `SURREALDB_*` in project `.env` files).
- **Data moves by export and import,** never by hand.
- **Install channels:** cargo first; a Nix flake for an easy setup is part of this release (operator, 2026-11-30); Homebrew comes later.
- **Out of scope:** roster fields in `.ws.ron`, `ws reset`, `specdev report`, LOCAL.md overlays; `ws apply` is on the roadmap.
- **specdev sets up the workspace; it doesn't drive it;** the crew is the project's business.

## Units

### 1. Polish window (current)

The operator uses the TUI and CLI for real (specdev and other projects). Friction goes into `ui.md` or `workflow.md` as units (or a line under `ctx.md` `## Inbox`); the crew builds them in small packages; each round ends with full checks, reinstall, and a checkpoint. Ends when the operator freezes the release.

### 2. Nix flake (from task 0011)

- 2026-12-13: folded into the stored task `install-channels` (binaries, Homebrew, Nix), which depended on `embedded-store-research` (n7dn). That task was dropped on 2026-12-16: the store stays SurrealDB, with embedded SurrealKV as the default since 2zgr, so no separate database deployment is needed. The items below stay as its design notes.

- [ ] `flake.nix` at the repo root: `rustPlatform.buildRustPackage` from the workspace with `cargoLock.lockFile = ./Cargo.lock`; the default package is the CLI (`cargoBuildFlags = ["-p" "specdev"]`), `specdev-server` a second package; `packages` for `aarch64-darwin`, `x86_64-darwin`, `x86_64-linux`, `aarch64-linux`; a `devShell` with the stable toolchain from `rust-toolchain.toml` if present
- [ ] `flake.lock`; ignore `result` in `.gitignore`
- [ ] the tests that need a SurrealDB (`kv-mem`) and herdr build in the sandbox, or `doCheck` runs only the plain unit tests (decide in Findings)
- [ ] README and `docs/getting-started.md`: `nix run github:oiwn/specdev`, `nix profile install github:oiwn/specdev#specdev-server`, the dev shell
- [ ] Manual check: `nix build .` and `nix build .#specdev-server` give working binaries on the operator's Mac

### 3. Docs and website (from task 0047)

- Done in 0047 (2026-11-24): the site check fixed, `docs/` and README brought to the 0.5 CLI, the decision model marked experimental, the landing page refreshed.
- [ ] refresh for what changed since: tasks in the store (no task files), task slugs, `service export|import|health`, the Pi switch, the TUI as specified in `specs/tui.md`, no `/v1`
- [ ] `specs/overview.md` (2,462 words against 1,500, still describes task files) and the `AGENTS.md` block from `specdev init`; `specs/roadmap.md` (still says "Next — release 0.5")
- [ ] `sh website/scripts/build.sh check` and `specdev check` pass
- [ ] deploy: the operator merges to `main` (or runs `pages.yml` there); the agent watches `gh run watch`
- [ ] verify: `https://oiwn.github.io/specdev/` and each guide answer 200, styles and fonts load
- [ ] the new site (Home, Workflow, TUI, Crew pages, generated TUI demos, crew demo, ai-fancy look): design in `specs/website.md`, work in stored task `website-ai-fancy`
- [ ] home page remarks (operator 2026-12-16):
  - done 2026-12-16: a "Related research" note under Workflow cites the SDAD paper (Nguyen & Nguyen, arXiv:2608.20341); each Features card has a hatched diagonal corner ribbon (Rust, terminal, 6 skills, embedded, local, and optional in pink); the Task store card says embedded, no database to set up;
  - open: choose the final headline; candidates are in `specs/website.md` Open.
- Manual checks: the landing page and guides read right on desktop and phone width; nothing describes task files or the MCP server; every mention of the decision model says it is experimental

### 4. Release prep (orchestrator)

- [ ] `CHANGELOG.md` (3,919 words against 3,000: compress older entries), `README.md`
- [ ] release notes name the breaking changes: tasks live in the store (task files gone, `specdev.toml` `[task] extra_fields`/`explicit_only`, `[quality.task]`, `[quality.grade.*]` ignored with a warning); `specdev stats` and every task command need a running server; no `/v1`
- [ ] check that `specdev-api` and `specdev-server` are free on crates.io; `cargo publish --dry-run` for every crate (a dependent crate's dry run fails until its dependency is published)
- [ ] install both binaries and the skills; `specdev skill check`, `specdev service health`, one live `specdev decide`

### 5. Publish (operator; from the release checklist)

- [ ] commit on `dev` (the hooks run the checks), `git push origin dev`
- [ ] `gh pr create --base main --head dev --title "release 0.5.2"`; `gh pr checks --watch` green
- [ ] merge: Release and Pages run; `gh run watch` the Release run. If it fails partway, `gh workflow run publish.yml` skips crates already published
- [ ] verify: `cargo search specdev` shows 0.5.2, `gh release view v0.5.2`, the site loads
- [ ] `cargo install specdev specdev-server`, `specdev skill install --local`, one live `specdev decide`

### Later

- **Homebrew tap (task 0012; moved into `install-channels` for launch, 2026-12-13):** a build matrix in `publish.yml` (macOS and Linux, arm and x86) attaches tarballs and a sha256 manifest to the GitHub release; `packaging/homebrew/specdev.rb` drafted here for the operator's `oiwn/homebrew-tap` repo; an optional `specdev-server` formula with a `service do` block; the first tap bump by hand.
- **Workspace lifecycle:** `ws down` leaves the herdr server running, and a restored layout breaks the next `ws up` ("exists but … not running"). Plan: probe herdr's `server.stop`, close agents then the workspace then the server, rebuild a restored workspace when `ws up` started the server itself.
- **Preloads:** one `args`/`env` example in the `workspace` skill.
- **Settings home:** user-level config and keys in `~/.config/specdev/` instead of `.env` files (`specs/roadmap.md`).
- **CI runs `--no-default-features`:** `ci.yml` runs only `cargo test --locked`; this track's Acceptance runs both.
- **Open decision:** a symposium `.gitignore` inside a bundled skill's folder keeps that skill ignored; orch recommends leaving it alone (the file is symposium's).

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --no-default-features
- [ ] cargo test --workspace
- [ ] cargo test --no-default-features
- [ ] cargo clippy --all-targets --all-features -- -D warnings
- [ ] specdev check
- [ ] specdev service health (server up, store connected to the Pi, decider ready)
- [ ] `nix build .` (from unit 2 on)

## Learned

- Same-crate packages break each other's build in a shared tree; parallel packages go to different crates, or the brief says "a build error in the other worker's files: wait and retry" (worked for S2 beside T5, 2026-11-30).
- A field deleted from a schema file leaves the store only through a pruning `surrealkit sync`; a table with rows refuses a narrower field type until the rows go or a `MIGRATE EXISTING ROWS` clause says what they become (2026-11-29).
- Switching binaries across a route change: the new CLI can't stop an old server; stop it by process once (2026-11-29).
- Calibration 2026-11-29 and 30 (two opencode workers, free model): S packages 15–35 min, M packages 7–55 min; a TUI M package grew to about 1,400 lines (closer to L). Review found one bug per M package, each where the tests seeded only the happy shape (a thread without a task, a third queued edit).
- For TUI flicker, capture the raw bytes under a pty with timestamps before guessing (2026-11-24).

## Checkpoints

- 2026-11-30 — task slugs: optional slug per task, unique per project, required on task new, every task command takes an id or a slug; TUI list shows ● slug with a status-colored dot, open tasks grouped by status, done and dropped apart; the TUI no longer advances tasks
- 2026-11-30 — store moved to the Pi by export and import (9 ms per call); health and status name the store and the decider; TUI keeps a scroll margin and its cache heals after a store switch
- 2026-11-29 — no API versioning (specdev_api::routes); specdev service export and import with a round-trip test and a cloud backup; TUI remark threads and instant writes with queued, rebased edits
- 2026-11-24 — skill install --local and skill update add a marked exceptions block to .agents/.gitignore when git would ignore the installed specdev skills; skill-stale points at skill update
- 2026-11-24 — specdev skill update refreshes specdev's bundled skills in every installed scope and skips the rest; skill check hints it
- 2026-11-24 — server-backed e2e tests are gated on the service feature; cargo test --no-default-features passes
- 2026-11-24 — tui: Enter or c on a ^^^/&&& block follows up on the block above, and the new remark lands after the last answer (confirmed live)
- 2026-11-24 — root package is the CLI; skill sources folded into skills/<name>/ as installed; no symlinks in the crate
- 2026-11-24 — tui draws each frame once, buffered and as a synchronized update, and only when something changed; no blink on first load (confirmed live)
- 2026-11-22 — ws up retries agent.start while herdr reports agent_pane_busy (fish passes 3/3); an error during ws up starts on a fresh line
- 2026-11-22 — hosted Jev replaces local TinyJev in specdev-server 0.3.0 (no candle, key from .env, decider_unconfigured without it); docs and site updated; Release workflow publishes each crate in dependency order

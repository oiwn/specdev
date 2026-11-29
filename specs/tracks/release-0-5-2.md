# Track: release 0.5.2

## Goal

Ship specdev 0.5.2, specdev-server 0.3.0 and specdev-api 0.2.0 in one batch:

- hosted Jev on OpenRouter instead of local TinyJev;
- tasks in the store (`specs/tracks/task-store.md`), usable day to day from the CLI and the TUI;
- the store moved from SurrealDB Cloud to the operator's Raspberry Pi on the LAN;
- the open release bugs and UI fixes fixed; docs and the website match.

Publishing and tagging are the operator's.

## State

- 2026-11-24: done and checkpointed: hosted Jev (server 0.3.0, no candle), the Release workflow for the workspace, `skill check` and `skill install` output, `skill update`, the `.agents/.gitignore` exceptions block, the TUI on tuirealm, the `&&&` follow-up fix. Versions are bumped; none of the four crates is on crates.io yet.
- 2026-11-28: the task-store batch landed (units 8–14 of `task-store.md`): projects by slug, `specdev task` on the store with the full pipeline, cross-project mail, the stored-task TUI view and editing. Uncommitted on `dev`.
- 2026-11-29: the cloud schema is synced and stored tasks are in real use (halalyx, asean-package). Fixed directly the same day: legacy `specdev.toml` keys warn instead of failing; hyphenated project slugs; remarks land under the picked item; every project's TUI shared one snapshot cache (`project.json`).
- Each cloud call costs 300–1300 ms, so the TUI feels slow; the Pi fixes the latency, the instant-writes unit fixes the waiting.

## Decisions

- **No API versioning** (operator, 2026-11-29: "remove v1, get rid of it completely"): routes have no `/v1` prefix, `specdev_api::v1` becomes `specdev_api::routes`; the CLI and server are released together.
- **No local inference.** `specdev decide` goes to hosted Jev through the server; only the server holds the key.
- **Credentials:** the server loads `.env` from its working directory, then `~/.specdev/.env`. One server serves every project, so `SURREALDB_*` and the key move to `~/.specdev/.env` with the Pi switch.
- **Site and docs don't advertise hosted Jev** (operator, 2026-11-24: "we'll don't have hosted Jev model").
- **Task slug** (operator, 2026-11-29): every task has a `slug`, chosen by the agent that creates it (`task new --slug`, required), unique within a project; the title can be long. Commands take the 4-character id or the slug.
- **Links, not loose strings** (operator: "holy, this is bad"): `project` on task, thread, message and cursor links to `project`; `task.parent` to `task`; `message.thread` and `cursor.thread` to `thread`; `message.reply_to` to `message`.
- **The store enforces its own rules:** `stage` is set exactly when status is `in-progress`; slugs match their format everywhere.
- **Data moves by export and import**, never by hand: export the cloud data first, change the schema, import into it, try it, then the same export and import move it to the Pi.
- **Remark threads** (operator, 2026-11-29): only the newest line of a thread is live; Enter rewords your unanswered `^^^`, or adds a follow-up after an `&&&`. Detail: `ui-fixes.md`.
- **Out of scope:** 0011 nix flake, 0012 Homebrew tap, 0015 and 0016 (need a Jev eval), roster fields in `.ws.ron`, `ws reset`, `specdev report`, LOCAL.md overlays; `ws apply` is on the roadmap.
- **specdev sets up the workspace; it doesn't drive it.** No commands wrap herdr's agent operations; the crew is the project's business.

## Units

### 0. Remove `v1` — done 2026-11-29

`specdev_api::routes`, unversioned routes, no "(api v1)"; specs and `docs/server.md` updated (done tasks and checkpoints stay as history). Switching binaries across this change: the new CLI can't stop an old server (`/v1/shutdown`), so stop that one by process once.

### 1. Store export and import — done 2026-11-29, live round trip pending

- `specdev service export [--all] [-o <file>]` and `specdev service import <file|-> [--dry-run] [--replace]` (`GET /export`, `POST /import`; `crates/server/src/export.rs`, `src/service/transfer.rs`): original record keys, one transaction per project, refusal on a clash unless `--replace`, 32 MiB import limit, 10-minute client timeout.
- Round trip on `mem://` covers two projects, every table, and a thread without a task (the first live export failed on exactly that: `record::id(NONE)`; fixed by orch).
- Backup of the cloud store: `~/.specdev/backups/cloud-2026-11-29.json` (3 projects: halalyx 1 task and 10 events, specdev 1 task and 4 threads, theorb empty); its dry-run import reads back clean.
- [ ] live: import the backup into the Pi's empty store, export it again, the two files match (unit 4)

### 2. Schema pass

Everything from Decisions (slug, links, rules) in one sync, plus the API cleanup.

- [ ] `task.slug`: `[a-z0-9-]`, 1–40, no leading or trailing hyphen, unique index on `project, slug`; `task new --slug` required; `task set <id> slug`; every command resolves an id or a slug
- [ ] record links per Decisions; queries bind them with `type::record(…)`, never by formatting an id into the SQL (the hyphenated-slug bug)
- [ ] every project-scoped route ensures the project record first (mail refused with "no such project" after the project rows were cleared, 2026-11-29; tasks already ensure it)
- [ ] `stage` assert against `status`; slug format asserts on every `project` value
- [ ] drop the empty `goal/plan/acceptance/review/summary` from the api types
- [ ] import refuses a task without a slug and lists them; `--slug <id>=<slug>` supplies one per task, so the agent names the old tasks once
- [ ] migrate: export (unit 1), clear the rows, `surrealkit sync`, import with slugs for the existing tasks; mail is trial data and may be dropped
- [ ] scenario tests: a slug taken twice, a task for an unregistered project refused, a dangling parent refused

### 3. TUI: stored tasks day to day

The `ui-fixes.md` units, as one package (same files):

- [ ] task list: `● <slug>` with the status dot (after unit 2)
- [x] remark threads: Enter (or `e`) rewords your newest unanswered `^^^`, or opens a follow-up after an `&&&`; `c` adds; `d` deletes only your newest unanswered `^^^` (T3, 2026-11-29)
- [x] instant writes: the edit shows at once in gray, `saving N…` then `saved`, rolled back on a refusal; edits queue and rebase over this TUI's own chain of one-version writes (a foreign write breaks the chain: a real conflict); events refetch only when the version moved (T3)
- [ ] the operator tries both live in `specdev tui`

### 4. Move the store to the Pi

- [x] the operator: SurrealDB on the Pi is ready (2026-11-29); the migration is planned after the current batch (E2, T3)
- [x] 2026-11-29: switched; the server talks to `agentpi` over the tailnet and the backup is imported. Edits made on the cloud after the backup (5ozm v4–v10, test remarks only) were not carried over, by choice.
- [ ] the TUI snapshot cache survives a store switch: it merges by `updated_since`, so a task the new store holds at a lower version is never refetched and every edit conflicts ("stale version 10, current is 3"). Fix: the cache records the store's identity (endpoint, namespace, database) and drops itself when it changes; a conflict refetches the task and takes the store's version even when it is lower. Workaround: delete `~/.specdev/cache/*.json`.
- [ ] `specdev service health` names the store (endpoint, namespace, database; never the user or password) and the decider (model, configured or not, no paid call). Today the cloud and the Pi look the same except for the latency (operator: "health should show which database is connected").
- [ ] latency over the tailnet is 170 ms, not a few ms: check whether Tailscale goes direct (`tailscale ping agentpi`) or through a relay, and try the LAN address
- [ ] reachable over the tailnet (`ws://`, or `wss://` through `tailscale serve`); `surrealkit sync` against it
- [ ] export from the cloud, `SURREALDB_*` for the Pi in `~/.specdev/.env`, restart the server, import
- [ ] live: `specdev service health` names the Pi; halalyx lists jcdd with its history; a TUI edit round-trips; the server log shows the latency drop
- [ ] `docs/server.md`: the switch steps and export and import

### 5. Docs and website (link: 0047)

Its plan, minus hosted Jev; plus `ws up|down|status`, the crew skills, the `skill` output, and tasks in the store (`specs/overview.md` and the `AGENTS.md` block from `init` still describe task files). The operator deploys from `main`.

- Open: should the docs describe `specdev decide` at all, or only not the key setup?

### 6. Release prep (orchestrator)

- [ ] `CHANGELOG.md` (over its word limit; compress older entries), `README.md`
- [ ] `cargo publish --dry-run` for every crate
- [ ] install both binaries and the skills, `specdev skill check`, `specdev service start`, one live `specdev decide`

### Later

- **Workspace lifecycle:** `ws down` leaves the herdr server running, and a restored layout breaks the next `ws up` ("exists but … not running"); plan in git history of this file (2026-11-24).
- **Preloads:** one `args`/`env` example in the `workspace` skill.
- **Orchestrator and crew skills:** research first (sources: `specs/specdev_proposals.md`, `specs/herdr.md` Gotchas).
- **Open decision:** a symposium `.gitignore` inside a bundled skill's folder keeps that skill ignored; orch recommends leaving it alone (the file is symposium's).

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --no-default-features
- [ ] cargo test --workspace
- [ ] cargo test --no-default-features
- [ ] cargo clippy --all-targets --all-features -- -D warnings
- [ ] specdev check
- [ ] export, import into an empty store, export again: identical files
- [ ] live on the Pi: `specdev service health`, then a task from new to done and a TUI edit

## Learned

- Same-crate packages break each other's build in a shared tree; parallel packages go to different crates (task-store batch, 2026-11-28).
- Calibration 2026-11-29: V (S, mechanical rename over ~40 files) 22 min; E1 (M) 7 min; E2 (S) 35 min; T3 (M) 41 min plus a fix round, ~1,400 lines in 9 files, so closer to L. Review caught one bug per M package (taskless thread in export, third queued edit in T3): tests seeded only the happy shape.
- A field deleted from a schema file is removed from the store only by a pruning `surrealkit sync`; a table with rows refuses a narrower field type until the rows go or a `MIGRATE EXISTING ROWS` clause says what they become (2026-11-29).

## Checkpoints

- 2026-11-29 — no API versioning (specdev_api::routes); specdev service export and import with a round-trip test and a cloud backup; TUI remark threads and instant writes with queued, rebased edits
- 2026-11-24 — skill install --local and skill update add a marked exceptions block to .agents/.gitignore when git would ignore the installed specdev skills; skill-stale points at skill update
- 2026-11-24 — specdev skill update refreshes specdev's bundled skills in every installed scope and skips the rest; skill check hints it
- 2026-11-22 — hosted Jev replaces local TinyJev in specdev-server 0.3.0 (no candle, key from .env, decider_unconfigured without it); docs and site updated; Release workflow publishes each crate in dependency order

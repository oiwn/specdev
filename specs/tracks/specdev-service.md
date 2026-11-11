# Track: specdev service — server, TinyJev, code stats, SurrealDB

A continuous task: ongoing work kept in one document that is updated in place. Old information is removed, not appended to. The operator verifies and commits at checkpoints. It never finishes on its own; only the operator closes or reshapes it.

Hand-run trial of the track idea (`specs/ideas.md`, "Continuous tasks"). specdev doesn't know about tracks yet: no frontmatter, no `## Log`, no gates. `specs/ctx.md` points here.

## How this file works

- **One section per unit** under `## Units`, in work order. A unit is roughly one commit: a goal line, `Status:`, Plan checkboxes, and at most five note bullets. Later units carry only goal and constraints; their Plan is written when they become current.
- **Rewrite, don't append.** When a decision changes, replace the old text. When a unit lands, delete its section, put one line in `## Checkpoints`, and update `## State` if what exists changed.
- **Checkpoint** = a point where the operator can check quickly and commit: the unit's Plan and the shared Acceptance are ticked, its Checks pass, `## State` is current. The agent stops there.
- **Inbox:** new ideas collect in `specs/ctx.md` under `## Inbox`. On request ("refresh the track") the agent moves them here into a unit, a decision, or `## Learned`, and deletes them from ctx.
- **Size:** `## State` and `## Decisions` stay short (about 15 bullets each); anything longer goes to `specs/overview.md` or `specs/binaries.md`.

## Goal

Agents call the `specdev` CLI; the CLI calls a local `specdev-server` for heavy work: TinyJev decisions, Rust code stats, outline and call graph, spec search, and memory, cached in SurrealDB. Ship it as release 0.5, then learn from real use what is worth keeping.

## State

- Workspace: `crates/cli` (`specdev`), `crates/server` (`specdev-server`), `crates/api` (`specdev-api`, shared v1 types and path rules). Contract: `specs/binaries.md`.
- Server: HTTP + JSON over a user-only Unix socket (axum); routes `GET /v1/status`, `POST /v1/decide`, `POST /v1/project/reset`. MCP is gone.
- Projects: trusted roots in `~/.specdev/trusted.toml` (via `specdev init`); the CLI sends `$PWD` in the `specdev-root` header.
- Concurrency: many CLIs can share one server and one checkout safely (locks and atomic writes; `specs/binaries.md`).
- Storage: one in-memory SurrealDB `=4.0.1` (`kv-mem`), empty after every restart; tables `meta`, `project`, plus empty `file`, `item`, `calls` for the code index.
- CLI: default `service` feature with `service status` and `decide`. `specdev stats` still runs the local syn engine.
- Checked by the operator 2026-11-11: `service status` from `specdev` and `exodata` shows two separate project records; model ready on Metal in about 1 s. The installed `specdev` is still 0.4.1 (no `service` command); use `cargo run -p specdev` until the release.

## Decisions

- Syn AST work lives in the server. CLI `stats` becomes a service client (breaking: needs a running server; say so in the 0.5 release notes).
- Cache freshness: mtime + size per file, re-parsed at request time, single-flight per project.
- The call graph matches callee names only (syn can't resolve types across crates); every answer says `approximate: true`.
- No migrations: the store is a cache; on schema change it is rebuilt. Durable data (memory) needs its own storage decision first.
- Retrieval: exact, structural, and full-text first; no embeddings until a separate proposal shows a gain over full-text.
- The binary never installs itself as a service and the CLI never starts the server; install is a script, `brew services`, or a foreground `serve`.
- Server budget: about 100 MB binary, about 2 GB total with TinyJev. CLI and server version independently.
- Workflow insights go to the operator first, then `specs/ideas.md`; usefulness research may conclude "drop it".

## Units

### stats cache

Goal: the server computes Rust code stats with syn, caches them per project, and serves `POST /v1/code/stats`.

Status: next.

- [ ] Copy the syn engine (`crates/cli/src/stats.rs`) into `crates/server/src/code/`; syn and proc-macro2 become server dependencies; read `[stats.rust]` thresholds from the project's `specdev.toml`.
- [ ] Store `file` (path, mtime, size, parse error) and `item` (function metrics with spans) by project id; owned summaries only (syn trees aren't `Send`). Leave room for outline fields and `calls`.
- [ ] Refresh under one lock per project: list `.rs` files (`git ls-files -co --exclude-standard`, else a walk skipping `target/` and `.git/`), re-parse changed files on `spawn_blocking`, drop vanished ones, record parse errors.
- [ ] `POST /v1/code/stats` (`{paths?}`, today's report shape); paths root-relative and validated by `specdev-api`.
- [ ] Fix the plural in `service status` storage line ("1 projects"); the file and item counts arrive in this unit anyway.
- [ ] Tests: cache hit, edit, deletion, parse error, two concurrent requests parse once (refresh counter in status), path escape, report equal to the CLI engine on a fixture. Measure cold/warm refresh and RSS; update `docs/server.md`.

### server presence in `specdev status`

Goal: `specdev status` shows whether `specdev-server` is up, checked with a cheap ping.

Status: planned; small.

- [ ] `GET /v1/ping` → `{"pong": true, "version", "api"}`: no project header, no storage or model access, so it answers even while the decide queue is full.
- [ ] `specdev status` (with the `service` feature) adds one line: `server: up (specdev-server 0.x, ping 2 ms)`, `server: not running (start with specdev-server serve)`, or `server: wrong API version`. Short connect timeout (about 300 ms); never fails the command; json/toon get a `server` field.
- [ ] Tests: ping route in `crates/server/tests/socket.rs`; CLI status with a fake server, with no server, and built with `--no-default-features` (no line).
- Operator wrote "stats command"; read as `specdev status` (the health summary). If `specdev stats` was meant, it gets the same line once it calls the server.

### CLI stats via the server

Goal: `specdev stats` calls `/v1/code/stats`; the CLI drops its syn engine.

Status: planned.

- [ ] Remove `crates/cli/src/stats.rs` and syn/proc-macro2 from the CLI; `list --stats` stays.
- [ ] `specdev stats [paths]` behind the `service` feature, cwd paths made root-relative; text, json, toon keep the report shape. `[stats.rust]` stays valid config.
- [ ] Migrate callers: `skills/code-health/SKILL.md` (and its `skill.rs` test), the `jev-hotspot` recipe in `justfile` (stale path; picks the first function instead of the worst), `docs/commands.md`, `docs/configuration.md`, `specs/overview.md`.
- [ ] CLI tests against a fake server; record CLI binary size before and after. Extra acceptance: `cargo build -p specdev --release --locked`.

### outline and call graph

Goal: `specdev code outline <path>` and `specdev code graph <name>` from the server's cached index.

Status: planned.

- [ ] Outline visitor (kind, qualified name, signature, doc, span, metrics) on `item`; call-edge visitor into `calls`, labeled as syntax relations; both use the stats cache refresh.
- [ ] `POST /v1/code/outline` (`{path}`) and `POST /v1/code/graph` (`{name, direction, depth ≤ 3}`, `approximate: true`).
- [ ] CLI `code outline` and `code graph [--direction callers|callees] [--depth N]` behind `service`; text, json, toon.
- [ ] Tests: fixture outline, callers and callees at depth 1 and 3, unknown name, path escape, edges after an edit; CLI tests on a fake server. Update `docs/server.md`.
- Check: the operator compares outline and graph answers with `rg` on this repo.

### background service

Goal: `scripts/install-server.sh` installs `specdev-server` and runs it as a per-user service (launchd on macOS, `systemd --user` on Linux).

Status: planned; after the CLI command set is final.

- [ ] POSIX sh: `cargo install specdev-server` (`--features decide-metal` on Apple Silicon, `--local` for `--path crates/server`), then `specdev-server prepare`; print each command, stop on failure.
- [ ] Write `~/Library/LaunchAgents/dev.specdev.server.plist` (load with `launchctl bootstrap gui/$(id -u)`) or `~/.config/systemd/user/specdev-server.service` (`enable --now`); RunAtLoad, restart on crash, `SPECDEV_*` variables copied; logs to `~/.specdev/logs/server.log`.
- [ ] `--uninstall` removes only the unit; `--status` shows the unit and whether the socket answers. Rerun is idempotent.
- [ ] Docs (`docs/server.md`, README): the script, `brew services` (later, via the Homebrew formula), or foreground `serve`; upgrade, restart, uninstall, logs, trusting projects. CLI-only installs never get a service or weights.
- Acceptance: `sh -n scripts/install-server.sh`, `shellcheck scripts/install-server.sh`. Check: the operator installs on their Mac, calls `service status` from two projects, restarts, both work; uninstall leaves no process or socket.

### feedback skill

Goal: the skill tells agents in any project to record specdev friction in that project's `specs/specdev.md`, so the AST/stats research has real input.

Status: planned; ships in 0.5.

- [ ] Rule in `skills/SKILL.md` (content routing): friction with specdev itself (missing command, confusing rule or refusal, bug, misfiring check) gets an entry; keep working inside the rules, never hand-edit state.
- [ ] Entry: date, workflow, what happened, evidence (command and output), suggestion. Created on first use, not by `init`. One example in `references/examples.md`.
- [ ] No entries for project bugs, nothing duplicating `ideas.md`, no approval per entry. Reinstall CLI and local skill; extra acceptance: `specdev skill check`.

### publish workflow

Goal: `specdev`, `specdev-server`, and `specdev-api` publish to crates.io and release independently from one workflow.

Status: planned.

- [ ] Make the CLI packageable: `skill.rs` embeds `skills/` and `references/` from outside the crate. Try symlinks in `crates/cli` first; if the packaged crate doesn't build, move the folders and fix links (`AGENTS.md`, `docs/`, website templates).
- [ ] Add `repository`, `readme`, `keywords`, `categories` to the server and api manifests.
- [ ] `publish.yml` per crate: trigger on `crates/*/Cargo.toml` on `main` plus manual dispatch; version from each manifest; skip versions already on crates.io; order api → server → CLI; tests on Linux and macOS (model-free, CPU).
- [ ] Tags: `vX.Y.Z` (CLI), `specdev-server-vX.Y.Z`, `specdev-api-vX.Y.Z`; reruns skip finished steps. README: install both binaries from crates.io.
- Today's workflow watches the root `Cargo.toml` (no version line), so it never triggers; only `specdev` 0.4.0 is on crates.io. Acceptance adds `cargo publish -p <crate> --dry-run --allow-dirty` for all three crates.

### release 0.5 — checkpoint

Goal: CLI 0.5.0, `specdev-server` 0.2.0, `specdev-api` 0.1.0.

Status: planned; the track's first milestone.

- [ ] Confirm every unit above has landed.
- [ ] Bump `crates/cli/Cargo.toml` 0.4.1 → 0.5.0 and `crates/server/Cargo.toml` 0.1.0 → 0.2.0.
- [ ] README synced with everything since 0.4.0; release notes name the `specdev stats` breaking change. CHANGELOG release entry only with the operator's go-ahead.
- [ ] `cargo install --path crates/cli`, `specdev skill install --local`, `specdev skill check` reports current. Hand over tag, release, and Pages to the operator.

### AST and stats usefulness (research)

Goal: find out which code-index questions actually help agents; dropping the index is a valid answer.

Status: after 0.5. Plan written when it starts.

- Inputs: `specs/specdev.md` from this repo and two real projects the operator names; ordinary agent sessions using `stats`, `code outline|graph`, and `rg`.
- Compare against `rg` and reading source: correct span, irrelevant hits, missed context, agent steps. Seed questions: `gates` in `state.rs`, `is_legal` in `transition.rs`, `task_diagnostics` in `check.rs`, the git-binding rationale in `overview.md`; add at least 10 labeled queries with misses and paraphrases.
- Exercise two worktrees, branch switch, deletion, malformed Rust, repeated names. Candidate queries: `task_context(id)`, `changes_since_index`.
- Output: keep/change/drop per command, and grade inputs for the complexity-hint draft 0016. No automatic code-health gate.

### TinyJev usefulness (research)

Goal: find decision points where TinyJev beats a simple rule or the agent's own judgment, or conclude there are none.

Status: after 0.5. Plan written when it starts.

- Separate applications: acceptance classification, routing, triage, priority, grade. At least 10 new held-out cases each, labels reviewed by the operator before scoring; 0022's six smoke cases (3/6 right, all under the 0.6 threshold) are for development only.
- Compare original prompt, richer prompt, deterministic rule, agent-only. Record all probabilities, confidence, abstention, latency, disagreements; keep inputs and results outside `/tmp`.
- Priority needs roadmap and dependency context; approval classification never authorizes anything. Decides drafts 0015 (ranking) and 0016 (complexity).

### spec index and scope overlap

Goal: `spec_search` over spec sections and `scope_overlap` between open tasks, as server endpoints with CLI commands.

Status: after 0.5. Names fixed when it starts.

- Index heading sections of `specs/` and open task files (path, heading path, span, text) with comrak, refreshed by mtime + size.
- Overlap reuses the CLI's scope semantics (exact path, directory prefix, `glob` with `require_literal_separator`); returns witnesses and unresolved patterns, never "safe to run in parallel". Copy the small matcher rather than pull service types into shared code.
- Fixtures: identical files, directory vs child, glob vs path, two globs, planned files not yet created, disjoint tasks. Check: the operator compares answers with direct search.

### evidence memory

Goal: remember, recall, correct, and forget verified observations and checkpoints across agent sessions.

Status: after 0.5; needs a durable storage decision first (the cache is in memory).

- Records: claim, author, scope (worktree by default), source paths/spans/hashes, validity, supersession. Corrections need the expected version; conflicting claims are returned with evidence, not resolved by recency.
- `forget` removes the payload and searchable copies; checkpoints are caller-supplied and never auto-applied; decision outcomes stay unknown until supplied.
- These are writing operations on the server's own store: get the operator's explicit decision before building them. Ships with a short usage skill.

## Acceptance

Run at every checkpoint; units list extras.

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo build --workspace`
- [ ] `cargo test --workspace`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `specdev check`

## Learned

- SurrealDB recurses deeply: debug builds need 8 MiB thread stacks; a cold debug build takes about 6 minutes.
- Storage added 51.7 MB to the server binary and about 30 MB idle RSS (model not loaded).
- Socket tests must not bind listeners in the test process (macOS close-on-exec race); make stale sockets by SIGKILLing a real server.

## Checkpoints

- 2026-11-11 — concurrency safety: CLI project lock on `specs/tasks/` plus atomic writes, server instance lock, CLI retries `busy` (rules in `specs/binaries.md`, Protocol).
- 2026-11-11 — 0039, 0040, 0041, 0028 accepted and closed (protocol, MCP removal, CLI client, in-memory storage).
- 2026-11-10 — track opened from tasks 0026, 0027, 0029, 0030, 0032, 0033, 0034, 0036, 0037, 0038, 0042.

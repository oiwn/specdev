# Track: release 0.5.2

## Goal

Ship specdev 0.5.2 and specdev-server 0.3.0 in one batch:

- decisions move from local TinyJev to hosted Jev on OpenRouter;
- the open release bugs and UI fixes are fixed;
- docs and the website match;
- release binaries are ready for a Homebrew tap.

Publishing and tagging are the operator's.

## State

- Opened 2026-11-22. Scope drafted; waiting for operator remarks before any unit starts.

## Decisions

- **No local inference.** specdev-server drops candle, tokenizers, hf-hub, Metal, and the model download. `specdev decide` goes to hosted Jev through the server.
- **Key from `.env` for now:** specdev-server loads it with `dotenvy` at startup, from its working directory (where `specdev service start` ran). Only the server holds the key; agents never see it. A user-level settings home is on the roadmap ("Settings home").
- **Out of scope:** 0011 nix flake (stays a draft), 0015 and 0016 (they need a Jev eval first), 0045 and 0048 (TUI work).
- **No ceremony:** small items are units here; only multi-step work gets a task file. Units that live in other tracks or tasks are linked, not copied.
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

`.env` isn't in `.gitignore`, so a key could be committed. Add it.

### 3. Release bugs (link)

Both units of [release-bugs](release-bugs.md): the fish-shell `agent_pane_busy` race in `ws up`, and an error landing on an open wait line.

### 4. UI fixes (link)

[ui-fixes](ui-fixes.md): close unit 1 (`skill check` output) after the operator looks at it; unit 2 is the `skill install` report (installed, updated, or unchanged).

### 5. Website and docs (link: [0047](../tasks/0047-website-pages-deploy.md))

Its plan, plus hosted Jev (key setup, no `prepare`), `ws up|down|status`, the crew skills, and the new `skill check` and `skill install` output. The operator deploys from `main`.

### 6. Homebrew (link: [0012](../tasks/0012-homebrew-tap.md))

Release tarballs and checksums in `publish.yml`, and the formula draft. The tap repo and the first `brew install` are the operator's.

### 7. Release prep (orchestrator)

- Versions: CLI 0.5.2, specdev-server 0.3.0; api and herdr only if they changed.
- `CHANGELOG.md`, `README.md`.
- `cargo publish --dry-run` for every crate.
- Install both binaries and the skills, then `specdev skill check`, `specdev service start`, and one live `specdev decide`.

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --no-default-features
- [ ] cargo test
- [ ] cargo test --all-features
- [ ] cargo clippy --all-targets -- -D warnings
- [ ] specdev check
- [ ] `cargo tree -p specdev-server` shows no candle, tokenizers, or hf-hub
- [ ] one live `specdev decide` returns answers with a logged cost

## Learned

## Checkpoints

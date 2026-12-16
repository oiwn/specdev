# Track: documentation

## Goal

Keep the user documentation (README, `docs/`, the website, the bundled skills) in step with what specdev does, and document new install and setup paths as they land.

## State

- 2026-12-15: the server's embedded SurrealKV store became the default (task 2zgr). `docs/server.md`, `docs/commands.md`, `README.md` and the CLI skill reference describe it; the website does not yet.

## Decisions

- **No `remote` feature flag** (operator 2026-12-16): the remote-only server stays `--no-default-features`. Cargo features only add, so a flag could not drop the embedded engine from a default build anyway. The docs explain it instead.

## Units

### Install variants (current)

- **Now:** `docs/server.md` names `--no-default-features`, but nothing documents the `just` recipes, and the website and `docs/getting-started.md` still describe the old remote-only setup.
- **Target:** document the two server builds and their recipes:
  - `just install-embedded`: the CLI plus the server with the embedded SurrealKV store in `~/.specdev/db`, the default, with no database setup; the clean server build takes several minutes.
  - `just install-remote`: the CLI plus the small remote-only server (`--no-default-features`), the advanced setup for a remote SurrealDB with `SURREALDB_*` and `surrealkit sync`.
- **Where:** `README.md` (Get started), `docs/getting-started.md`, `docs/server.md` (Install and start), the website install section.
- **Also say:** `--no-default-features` leaves only the remote store and skips compiling the embedded engine (about a minute instead of about eight, 7 MB instead of 53 MB); every build, the default one included, uses a remote store when `SURREALDB_HOST` is set; the prebuilt binaries, once `release-binaries` (tmnq) ships.

## Acceptance

- `sh website/scripts/build.sh check` passes
- `specdev check` passes

## Learned

## Checkpoints

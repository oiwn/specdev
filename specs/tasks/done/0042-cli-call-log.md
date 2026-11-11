---
id: 0042-cli-call-log
status: done
scope: [crates/cli, crates/api, references/cli.md, docs/commands.md, crates/server, docs/server.md, references/config.md, docs/configuration.md, specs/binaries.md]
created: 2026-11-11
source: Operator 2026-11-11: log every specdev call per session for later analysis of how agents use the skills
---
# Task: cli call log

## Context

Goal: a raw log of every specdev call, for later statistics on how agents use specdev and its skills: which commands, with what arguments, in what order, how often they fail or get refused, per session. specdev can only see its own invocations; other tool calls (file reads, edits, shell) belong to the harness and stay out of scope. Agent-agnostic: no harness-specific session ids or hooks.

## Plan

- [x] Shared `specdev-api` module `calllog`: `specdev-session` header constant, `enabled()` (`SPECDEV_CALL_LOG=0` turns it off), `session(root)` (`SPECDEV_SESSION`, else the project root), UTC month from epoch millis, `append()` to `$SPECDEV_HOME/logs/calls-YYYY-MM.jsonl` (dir 0700, file 0600, one O_APPEND write per line; no rotation), and the `CliCall`/`ServerCall` record types tagged by `source`.
- [x] CLI: one line per invocation with the whole call: start time, duration in ms, session, cwd, version, full argv including prose, `decide` stdin, exit code, error or refusal text, error kind. Clap errors (bad flags, help) are logged too. Stdout is not recorded in v1. A write failure never changes output or exit code. `[log] calls = false` in `specdev.toml` also opts out.
- [x] CLI client sends `specdev-session` on every server request.
- [x] Server: the request middleware logs method, path, status, duration, session (header, else the root header), root, request body, and the error message of failed responses; written off the async runtime; `SPECDEV_CALL_LOG=0` opts out. Request content stays out of the tracing log.
- [x] Docs: `references/cli.md`, `docs/commands.md`, `docs/server.md`, `references/config.md`, `docs/configuration.md`, `specs/binaries.md`; privacy note: the log keeps full arguments and request bodies in `~/.specdev/logs/`.
- [x] Tests: full CLI calls with prose and timings, session fallback and override, refusal and clap errors, `decide` stdin and the session header, both opt-outs, unwritable log dir, file mode; server lines for status and a failed decide; month boundaries.
- Not in this task: a `specdev log summary` command. Analysis comes later, likely as its own crate, once enough data has accumulated (operator remark, 2026-11-11).

## Acceptance

- [x] `cargo fmt --all -- --check`
- [x] `cargo build --workspace`
- [x] `cargo test --workspace`
- [x] `cargo clippy --workspace --all-targets -- -D warnings`
- [x] `specdev check`

## Review

- Matches the Plan and the approved scope. Shared code in `crates/api/src/calllog.rs`; CLI wrapper `crates/cli/src/calllog.rs` hooked at the start and end of `main()` (including clap errors via `try_parse`); server logging in the `log` middleware of `crates/server/src/http.rs`, buffering bodies (64 KiB cap, now enforced there with 413) and appending on `spawn_blocking`.
- Verified by hand: two CLI calls with a temp `SPECDEV_HOME` gave two lines (session override and project-root fallback, error text and kind), file mode 0600. `--no-default-features` builds clean.
- Limits: stdout isn't recorded; no rotation; the server can't see a project's `[log] calls = false` (only `SPECDEV_CALL_LOG=0`); calls that panic aren't logged. The existing CLI test suite runs with `SPECDEV_CALL_LOG=0` so it never writes to the real home.
- `check` warns: 9 scope entries (limit 6); most are docs touched by the shared design.

## Summary

Call log: every `specdev` call and `specdev-server` request is appended to `~/.specdev/logs/calls-YYYY-MM.jsonl` with full arguments, `decide` input, exit code or status, error text, timing, and a shared session (`SPECDEV_SESSION`, else the project root); off with `SPECDEV_CALL_LOG=0` or `[log] calls = false`.

## Log

- 2026-11-11 created: cli call log
- 2026-11-11 set source Operator 2026-11-11: log every specdev call per session for later analysis of how agents use the skills
- 2026-11-11 scope add crates/cli — call log in the CLI, shared paths in specdev-api, docs
- 2026-11-11 scope add crates/api — call log in the CLI, shared paths in specdev-api, docs
- 2026-11-11 scope add references/cli.md — call log in the CLI, shared paths in specdev-api, docs
- 2026-11-11 scope add docs/commands.md — call log in the CLI, shared paths in specdev-api, docs
- 2026-11-11 scope add crates/server — server request log, [log] calls option, protocol header
- 2026-11-11 scope add docs/server.md — server request log, [log] calls option, protocol header
- 2026-11-11 scope add references/config.md — server request log, [log] calls option, protocol header
- 2026-11-11 scope add docs/configuration.md — server request log, [log] calls option, protocol header
- 2026-11-11 scope add specs/binaries.md — server request log, [log] calls option, protocol header
- 2026-11-11 draft approved: Approved 0042: log every specdev CLI call and specdev-server request to ~/.specdev/logs/calls-YYYY-MM.jsonl through a shared specdev-api module, with full arguments including prose, decide input, exit code or status, error text, and timing; session from SPECDEV_SESSION or the project root, passed to the server in a header; on by default, SPECDEV_CALL_LOG=0 (both) or [log] calls = false (CLI) to opt out; no summary command yet.
- 2026-11-11 advance draft → ready
- 2026-11-11 scope approved: crates/cli, crates/api, references/cli.md, docs/commands.md, crates/server, docs/server.md, references/config.md, docs/configuration.md, specs/binaries.md
- 2026-11-11 advance ready → in-progress/implement
- 2026-11-11 baseline: skills/SKILL.md@ab35261554df
- 2026-11-11 advance in-progress/implement → in-progress/verify
- 2026-11-11 advance in-progress/verify → in-progress/review
- 2026-11-11 advance in-progress/review → approval
- 2026-11-11 approved: Accepted 0042: CLI and server call log in ~/.specdev/logs/calls-YYYY-MM.jsonl with full arguments, decide input, status, errors, timing, and shared sessions; opt-out via SPECDEV_CALL_LOG=0 or [log] calls = false.
- 2026-11-11 advance approval → done

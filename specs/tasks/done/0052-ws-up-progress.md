---
id: 0052-ws-up-progress
status: done
scope: [crates/cli/src/ws/up.rs, crates/cli/src/ws/progress.rs, crates/cli/src/ws.rs]
created: 2026-11-22
source: specs/roadmap.md: ws up progress display (operator 2026-11-22)
---
# Task: ws up progress

## Context

`specdev ws up` collects its steps in `UpReport.steps` and prints them only at the end, so the user stares at a silent terminal while herdr starts, tabs are built, and agents settle (the slow part: up to 60 s per agent, `AGENT_READY_MS`). Code: `crates/cli/src/ws/up.rs` (`run`, `build`, `settle`).

## Plan

- [x] **Live mode** is on only when the format is text and stdout is a terminal. Otherwise behavior and output stay exactly as today: JSON/TOON is one final report, and piped text prints all steps at the end.
- [x] New `crates/cli/src/ws/progress.rs`: a `Progress` that owns the step list and, in live mode, writes each step to a `Write` the moment it is pushed. Generic over the writer so tests use a `Vec<u8>`. No new crates (no `indicatif`); plain `\r` and the ANSI clear-line sequence `\x1b[2K` for the one updating line.
- [x] `run` and `build` push steps through `Progress` instead of a bare `Vec<String>`. In live mode the final text report prints only the `attach:` line, so no step appears twice.
- [x] Before the herdr server start, print `starting herdr session <name>…` live, since `start_server` may take up to 15 s.
- [x] **Settling agents:** `settle` waits in 1 s slices (`agent_wait` with a 1 s timeout, repeated until `AGENT_READY_MS` in total) and, in live mode, redraws one line per agent: `  coder: waiting for opencode… 7 s`. When it settles, the line is replaced by the final step (`  coder: opencode agent ready (idle)`). The 60 s cap and the "launched, not ready" result stay as today.
- [x] Tests (inline in `progress.rs`): live mode writes each step as it is pushed and the final text omits them; non-live mode writes nothing until the end; the waiting line is cleared and replaced by the settled step. `up.rs` keeps its existing tests unchanged.

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo build --no-default-features
- [x] cargo test
- [x] cargo test --all-features
- [x] cargo clippy --all-targets -- -D warnings
- [x] specdev check

## Summary

`specdev ws up` shows its steps live on a terminal, with a counting wait line per settling agent; JSON, TOON, and piped output are unchanged.

## Findings

- Coder (opencode, GLM-5.3): `Progress<W: Write>` flushes every live write, since `Stdout` line buffering would hold back the newline-less wait line; write errors are ignored as cosmetic. The only non-live change: `settle` makes up to 60 one-second `agent.wait` calls instead of one 60 s call.
- A 1 s `agent.wait` returns herdr's `timeout` code after 1.05 s (measured by the orchestrator); `AgentWaitParams.timeout_ms` has minimum 0.

## Review

- Matches the Plan and stays inside scope; tests cover live, non-live, and the cleared wait line.
- **Minor, not fixed:** if `start_server` or a settle wait fails while a wait line is open, the error lands on stderr after it on the same line. Cosmetic; left for later.
- `into_inner` returns the writer, which `run` discards; harmless.

## Test report

- **Pass** — build and lifecycle: `cargo build -p specdev` clean; `ws status` lists the three agents `agent idle`; `ws down` closes the workspace on both runs.
- **Pass** — steps one per line in `up.log` (after `script`'s own `^D^H^H` artifact): `started herdr session task_0052 (herdr 0.9.5)`, `created workspace task_0052 (w1) in …`, `tab crew (w1:t2)`, then one settled-agent line per agent.
- **Pass** — wait lines count up and are cleared: `  s-orch: waiting for claude… 1 s` → `2 s` → `3 s`, each redraw preceded by `\r` + `\x1b[2K` (shown as `^M^[[2K` by `cat -v`) and replaced by `  s-orch: claude agent ready (idle)`; the `starting herdr session task_0052…` line is cleared the same way; `s-coder`/`s-tester` settled inside the first slice, so no wait line for them.
- **Pass** — no step printed twice: after the last step the live output adds only `attach: herdr session attach task_0052`.
- **Pass** — `up.json` is one JSON report: a single object (`session`, `workspace`, `steps` with 5 entries, `attach`), 373 bytes, parses as one document.
- **Environment flake, pre-existing (not 0052)** — with the machine's default fish panes, `ws up` failed 5/5 at the first agent start: `error: crew/s-orch: herdr: agent_pane_busy: agent target pane w1:p2 is not an available shell`; the pane shows an idle shell seconds later, a manual `herdr agent start` into it succeeds, and `git diff HEAD` confirms 0052 does not touch the `layout.apply` → `agent.start` ordering. Both passing runs started the session server with `SHELL=/bin/zsh` (faster pane-shell startup) to win the race.

## Manual checks

- [x] In a real terminal, `specdev ws up` on a scratch `.ws.ron` (its own `session`, one opencode agent) shows each step as it happens and a counting wait line for the agent; then `specdev ws down`. — agent: tester ran `ws up --no-attach` under `script` (a pty) on the `task_0052` stand (claude + 2 opencode); the orchestrator read the raw `target/stand/up.log`: steps one per line, `waiting for claude… 1 s` → `3 s` cleared by `\r\x1b[2K`, no step repeated.

## Log

- 2026-11-22 created: ws up progress
- 2026-11-22 set source specs/roadmap.md: ws up progress display (operator 2026-11-22)
- 2026-11-22 scope add crates/cli/src/ws/up.rs — steps are reported as they happen; settle waits in short slices
- 2026-11-22 scope add crates/cli/src/ws/progress.rs — new: live step printer, testable over any Write
- 2026-11-22 scope add crates/cli/src/ws.rs — declare mod progress
- 2026-11-22 draft approved: Approved 0052-ws-up-progress: live step-by-step progress for specdev ws up on a terminal (steps printed as they happen, a counting wait line per settling agent), text-on-terminal only; scope crates/cli/src/ws/up.rs, crates/cli/src/ws/progress.rs, crates/cli/src/ws.rs.
- 2026-11-22 advance draft → ready
- 2026-11-22 scope approved: crates/cli/src/ws/up.rs, crates/cli/src/ws/progress.rs, crates/cli/src/ws.rs
- 2026-11-22 advance ready → in-progress/implement
- 2026-11-22 advance in-progress/implement → in-progress/verify
- 2026-11-22 advance in-progress/verify → in-progress/review
- 2026-11-22 advance in-progress/review → approval
- 2026-11-22 approved: Accepted 0052-ws-up-progress: specdev ws up shows its steps live on a terminal with a counting wait line per settling agent; JSON, TOON and piped output unchanged.
- 2026-11-22 advance approval → done

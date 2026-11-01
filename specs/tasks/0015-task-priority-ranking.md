---
id: 0015-task-priority-ranking
status: draft
scope: [src/main.rs, src/decide.rs, src/config.rs, specdev.toml, tests/cli.rs, src/task/cmd.rs]
created: 2026-10-31
source: https://github.com/oiwn/specdev/issues/24
depends: [0013-local-decision-model-spike]
---
# Task: task priority ranking

## Plan

- [ ] `src/decide.rs` runtime behind the `decide` feature, off by default (in-process candle inference per 0013's proven port); graceful skip with a warning when the feature is off or the model cache is missing
- [ ] Build per-task state for open tasks (id, title, status, age, scope size, depends); ask one ranking `choice` question through the pointer head; probabilities always shown
- [ ] `specdev task list --rank` renders the ranked queue; unranked output stays the default; ranking is advisory only (zero-shot misses pipeline nuances — 0013 Findings)
- [ ] Tests replay the golden fixtures through the decide path; CI never builds the feature or downloads the model

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --features decide --examples
- [ ] cargo test
- [ ] cargo clippy --all-features --all-targets -- -D warnings
- [ ] specdev check

## Manual checks

- [ ] Ranking quality against the user's local server looks right — user: "…"

## Context

Issue #24, first of the two chokepoints (priority + complexity, both decided). Firmed 2026-10-31 against 0013: in-process runtime, no server, no HTTP. Zero-shot ranking is advisory signal with probabilities, never a silent decision; the fine-tuning lever is noted in 0013 Findings.

## Log

- 2026-10-31 created: task priority ranking
- 2026-10-31 set source https://github.com/oiwn/specdev/issues/24
- 2026-10-31 set depends 0013-local-decision-model-spike
- 2026-10-31 scope add src/main.rs — decide module + config, task list --rank wiring, mocked e2e tests; firm up after the spike
- 2026-10-31 scope add src/decide.rs — decide module + config, task list --rank wiring, mocked e2e tests; firm up after the spike
- 2026-10-31 scope add src/config.rs — decide module + config, task list --rank wiring, mocked e2e tests; firm up after the spike
- 2026-10-31 scope add specdev.toml — decide module + config, task list --rank wiring, mocked e2e tests; firm up after the spike
- 2026-10-31 scope add tests/cli.rs — decide module + config, task list --rank wiring, mocked e2e tests; firm up after the spike
- 2026-10-31 scope add src/task/cmd.rs — task list lives in task/cmd.rs; --rank wiring lands there

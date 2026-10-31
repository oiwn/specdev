---
id: 0015-task-priority-ranking
status: draft
scope: [src/main.rs, src/decide.rs, src/config.rs, specdev.toml, tests/cli.rs]
created: 2026-10-31
source: https://github.com/oiwn/specdev/issues/24
depends: [0013-local-decision-model-spike]
---
# Task: task priority ranking

## Plan

- [ ] `[decide]` config: `enabled = false` by default, endpoint, transport per 0013's findings; graceful skip with a warning when disabled or unreachable
- [ ] Build per-task state for open tasks (id, title, status, age, scope size, depends); ask one ranking question in the model's native shape; parse answers with their probabilities
- [ ] `specdev task list --rank` renders the ranked queue; unranked output stays the default
- [ ] Tests with a mocked transport; CI never touches the network

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo test
- [ ] cargo clippy --all-targets -- -D warnings
- [ ] specdev check

## Manual checks

- [ ] Ranking quality against the user's local server looks right — user: "…"

## Context

Issue #24, first of the two chokepoints (priority + complexity, both decided). The plan is coarse on purpose: 0013's findings fix the model, endpoint shape, and transport — firm this plan before approval. Probabilities are always shown; nothing ranks silently.

## Log

- 2026-10-31 created: task priority ranking
- 2026-10-31 set source https://github.com/oiwn/specdev/issues/24
- 2026-10-31 set depends 0013-local-decision-model-spike
- 2026-10-31 scope add src/main.rs — decide module + config, task list --rank wiring, mocked e2e tests; firm up after the spike
- 2026-10-31 scope add src/decide.rs — decide module + config, task list --rank wiring, mocked e2e tests; firm up after the spike
- 2026-10-31 scope add src/config.rs — decide module + config, task list --rank wiring, mocked e2e tests; firm up after the spike
- 2026-10-31 scope add specdev.toml — decide module + config, task list --rank wiring, mocked e2e tests; firm up after the spike
- 2026-10-31 scope add tests/cli.rs — decide module + config, task list --rank wiring, mocked e2e tests; firm up after the spike

---
id: 0016-task-complexity-hint
status: draft
scope: [src/decide.rs, src/task/cmd.rs, src/main.rs, tests/cli.rs]
created: 2026-10-31
source: https://github.com/oiwn/specdev/issues/24
depends: [0013-local-decision-model-spike]
---
# Task: task complexity hint

## Plan

- [ ] Complexity state per task: prose (plan steps, scope) plus 0014's stats over scope files as deterministic input
- [ ] Surface a grade suggestion as a note in `task show <id>` output, with the model's confidence; never write `grade` automatically — that stays a visible `task set` by the agent
- [ ] Same feature gate and graceful skip as 0015 (`decide` feature, off by default)
- [ ] Tests replay golden fixtures through the decide path

## Acceptance

- [ ] cargo fmt --check
- [ ] cargo build
- [ ] cargo build --features decide --examples
- [ ] cargo test
- [ ] cargo clippy --all-features --all-targets -- -D warnings
- [ ] specdev check

## Manual checks

- [ ] Hints match the user's own judgment on real drafts — user: "…"

## Context

Issue #24, second chokepoint. Depends on 0013; pairs with 0014's stats as input (a hard `depends` on 0014 can be added at review if the coupling proves strict). Firmed 2026-10-31: in-process runtime behind the same `decide` feature as 0015, no server.

## Log

- 2026-10-31 created: task complexity hint
- 2026-10-31 set source https://github.com/oiwn/specdev/issues/24
- 2026-10-31 set depends 0013-local-decision-model-spike
- 2026-10-31 scope add src/decide.rs — complexity question through the decide module, task show hint; firm up after the spike
- 2026-10-31 scope add src/task/cmd.rs — complexity question through the decide module, task show hint; firm up after the spike
- 2026-10-31 scope add src/main.rs — complexity question through the decide module, task show hint; firm up after the spike
- 2026-10-31 scope add tests/cli.rs — complexity question through the decide module, task show hint; firm up after the spike

---
id: 0016-task-complexity-hint
status: draft
scope: [crates/server/src/decide.rs, src/task/cmd.rs, src/main.rs, tests/cli.rs]
created: 2026-10-31
source: https://github.com/oiwn/specdev/issues/24
depends: [0013-local-decision-model-spike, 0024-mcp-server-bootstrap]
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

2026-11-04 architecture update supersedes the CLI feature/no-server placement above: inference belongs to MCP (0024). Application research 0026 and AST/stats research 0027 must justify whether task grading benefits from the model and which source/context signals help. Revise this Plan, Acceptance, and scope before approval; 0014's metrics engine is delivered, not evidence that complexity hints are accurate. In particular, the current hotspot recipe selects a source-order function and lacks code context. Keep grade changes explicit and operator-visible. See `specs/binaries.md` and 0022.

## Log

- 2026-10-31 created: task complexity hint
- 2026-10-31 set source https://github.com/oiwn/specdev/issues/24
- 2026-10-31 set depends 0013-local-decision-model-spike
- 2026-10-31 scope add src/decide.rs — complexity question through the decide module, task show hint; firm up after the spike
- 2026-10-31 scope add src/task/cmd.rs — complexity question through the decide module, task show hint; firm up after the spike
- 2026-10-31 scope add src/main.rs — complexity question through the decide module, task show hint; firm up after the spike
- 2026-10-31 scope add tests/cli.rs — complexity question through the decide module, task show hint; firm up after the spike
- 2026-11-04 set depends 0013-local-decision-model-spike, 0026-tinyjev-application-research, 0027-ast-stats-application-research, 0024-mcp-server-bootstrap
- 2026-11-10 scope rm src/decide.rs — workspace split (0023): old src/ paths moved under crates/
- 2026-11-10 scope rm src/task/cmd.rs — workspace split (0023): old src/ paths moved under crates/
- 2026-11-10 scope rm src/main.rs — workspace split (0023): old src/ paths moved under crates/
- 2026-11-10 scope rm tests/cli.rs — workspace split (0023): old src/ paths moved under crates/
- 2026-11-10 scope add crates/server/src/decide.rs — workspace split (0023): old src/ paths moved under crates/; still gated on 0026/0027, plan rewritten before approval
- 2026-11-10 scope add crates/cli/src/task/cmd.rs — workspace split (0023): old src/ paths moved under crates/; still gated on 0026/0027, plan rewritten before approval
- 2026-11-10 scope add crates/cli/src/main.rs — workspace split (0023): old src/ paths moved under crates/; still gated on 0026/0027, plan rewritten before approval
- 2026-11-10 scope add crates/cli/tests/cli.rs — workspace split (0023): old src/ paths moved under crates/; still gated on 0026/0027, plan rewritten before approval
- 2026-11-10 set depends 0013-local-decision-model-spike, 0024-mcp-server-bootstrap
- 2026-11-24 scope add src/task/cmd.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope add src/main.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope add tests/cli.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/src/task/cmd.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/src/main.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/tests/cli.rs — root package is the CLI (2026-11-24): crates/cli moved to the root

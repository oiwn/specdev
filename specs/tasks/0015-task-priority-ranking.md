---
id: 0015-task-priority-ranking
status: draft
scope: [specdev.toml, crates/server/src/decide.rs, src/main.rs, src/config.rs, tests/cli.rs, src/task/cmd.rs]
created: 2026-10-31
source: https://github.com/oiwn/specdev/issues/24
depends: [0013-local-decision-model-spike, 0024-mcp-server-bootstrap]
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

2026-11-04 architecture update supersedes the CLI/in-process placement above: TinyJev/Candle moves into the separate MCP binary (0024). This remains a candidate feature, gated on application research 0026; revise this Plan, Acceptance, and scope before approval rather than implementing the old `task list --rank` feature-gate plan. Ranking needs roadmap/dependency context and a comparison with deterministic queue order; the `justfile` loop currently scores each task independently and does not sort. Preserve existing runtime parity evidence from 0013/0018 without treating it as ranking-quality evidence. See `specs/binaries.md` and 0022.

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
- 2026-11-04 set depends 0013-local-decision-model-spike, 0026-tinyjev-application-research, 0024-mcp-server-bootstrap
- 2026-11-10 scope rm src/main.rs — workspace split (0023): old src/ paths moved under crates/
- 2026-11-10 scope rm src/decide.rs — workspace split (0023): old src/ paths moved under crates/
- 2026-11-10 scope rm src/config.rs — workspace split (0023): old src/ paths moved under crates/
- 2026-11-10 scope rm tests/cli.rs — workspace split (0023): old src/ paths moved under crates/
- 2026-11-10 scope rm src/task/cmd.rs — workspace split (0023): old src/ paths moved under crates/
- 2026-11-10 scope add crates/cli/src/main.rs — workspace split (0023): old src/ paths moved under crates/; still gated on 0026, plan rewritten before approval
- 2026-11-10 scope add crates/server/src/decide.rs — workspace split (0023): old src/ paths moved under crates/; still gated on 0026, plan rewritten before approval
- 2026-11-10 scope add crates/cli/src/config.rs — workspace split (0023): old src/ paths moved under crates/; still gated on 0026, plan rewritten before approval
- 2026-11-10 scope add crates/cli/tests/cli.rs — workspace split (0023): old src/ paths moved under crates/; still gated on 0026, plan rewritten before approval
- 2026-11-10 scope add crates/cli/src/task/cmd.rs — workspace split (0023): old src/ paths moved under crates/; still gated on 0026, plan rewritten before approval
- 2026-11-10 set depends 0013-local-decision-model-spike, 0024-mcp-server-bootstrap
- 2026-11-24 scope add src/main.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope add src/config.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope add tests/cli.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope add src/task/cmd.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/src/main.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/src/config.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/tests/cli.rs — root package is the CLI (2026-11-24): crates/cli moved to the root
- 2026-11-24 scope rm crates/cli/src/task/cmd.rs — root package is the CLI (2026-11-24): crates/cli moved to the root

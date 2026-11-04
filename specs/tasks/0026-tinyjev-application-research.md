---
id: 0026-tinyjev-application-research
status: draft
scope: [specs/tasks/0026-tinyjev-application-research.md, specs/ideas.md]
created: 2026-11-04
source: User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
depends: [0018-decide-runtime]
---
# Task: tinyjev application research

## Plan

- [ ] Inventory actual decision points from `justfile`, the decide skill, tasks 0015/0016, and operator workflows; state the action each candidate improves and the information it needs.
- [ ] Build a sourced, labeled evaluation set with operator-reviewed expectations; compare original/richer prompts against deterministic rules and the agent's existing judgment. Avoid tuning and evaluating on the same six smoke cases.
- [ ] Measure accuracy, confidence/abstention coverage, errors, and full request versus warm inference latency; retain probabilities, input/model revisions, and observed outcomes. Evaluate task priority only with roadmap/dependency context and complexity only with meaningful source context.
- [ ] Recommend useful applications or explicitly reject them; define a concise skill/tool usage contract and propose revised MCP-based plans for 0015/0016 only when evidence warrants them. Discuss workflow insights with the operator before adding them to ideas.

## Acceptance

- [ ] `specdev fmt specs/tasks/0026-tinyjev-application-research.md --check`
- [ ] `specdev check`

## Manual checks

- [ ] Operator reviews the labeled cases, measured results, recommended applications, and rejected candidates.

## Context

There was no dedicated application-research task: 0013/0017/0018 proved runtime/parity, 0019 exposes the CLI, 0020 installs an experimental skill, and 0015/0016 are feature drafts. This task completes the usage question left open by research 0022; it can start with the existing CLI/reference runtime before MCP exists.

0022's six labeled acceptance/routing smoke probes matched 3/6 top labels, all below the skill's suggested 0.6 normalized-confidence threshold. Wrong examples: `looks good` labeled observable behavior; Candle/Metal gotcha and completed JSON/tests routed to current context. This does not establish representative accuracy or calibration. The current priority recipe lacks roadmap/dependency context and its rank loop does not sort. Approval/review classification cannot establish operator authorization.

Findings and complete probe paths are in 0022. The new binary contract moves inference into MCP; useful application decisions remain advisory, visible, and evidence-driven. No new product feature, model fine-tuning, or automatic pipeline gate in this task. Preserve research observations here; add new persistent experiment files only after declaring their scope.

## Summary

Evaluate concrete TinyJev applications against simpler baselines and recommend evidence-supported MCP/skill usage.

## Log

- 2026-11-04 created: tinyjev application research
- 2026-11-04 scope add specs/tasks/0026-tinyjev-application-research.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add specs/ideas.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0018-decide-runtime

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
- [ ] Recommend useful applications or explicitly reject them; define a concise skill/tool usage contract and propose revised service-based plans for 0015/0016 only when evidence warrants them. Discuss workflow insights with the operator before adding them to ideas.

## Acceptance

- [ ] `specdev fmt specs/tasks/0026-tinyjev-application-research.md --check`
- [ ] `specdev check`

## Manual checks

- [ ] Operator reviews the labeled cases, measured results, recommended applications, and rejected candidates.

## Context

There was no dedicated application-research task: 0013/0017/0018 proved runtime/parity, 0019 exposed the CLI, 0020 installed an experimental skill, and 0015/0016 are feature drafts. User accepted the 0022 handoff: this task owns broader decision-usefulness evaluation. It can use the existing reference build before migration; after 0023, use the MCP-owned runtime/test tooling, never restore inference to CLI.

0022's six labeled acceptance/routing smoke probes matched 3/6 top labels, all below the skill's suggested 0.6 normalized-confidence threshold. Wrong examples: `looks good` labeled observable behavior; Candle/Metal gotcha and completed JSON/tests routed to current context. This does not establish representative accuracy or calibration. The current priority recipe lacks roadmap/dependency context and its rank loop does not sort. Approval/review classification cannot establish operator authorization.

Findings and complete probe paths are in 0022. Inference lives in the separate service binary (today `specdev-mcp`, whose `decide` tool works for running cases); the CLI-to-service protocol is researched in 0039. Useful application decisions remain advisory, visible, and evidence-driven. No new product feature, model fine-tuning, or automatic pipeline gate in this task. Preserve research observations here; add new persistent experiment files only after declaring their scope.

## Evaluation handoff

- Separate acceptance classification, routing, issue triage, priority, and grade advice; do not pool them into one accuracy claim. Begin with at least 10 new cases per selected classification application, including ambiguous/conditional cases; operator reviews labels before scoring. Small sets screen candidates rather than establish general accuracy.
- Compare original prompt, richer task-specific instructions, deterministic rules, and agent-only judgment on the same held-out cases. Freeze prompts/labels before the held-out run; keep the six 0022 smoke cases as development examples. Routing baseline uses the skill's explicit content-home rules; acceptance baseline distinguishes exact commands, observable outcomes, and vague language without executing anything.
- Record all option probabilities, normalized confidence, top-label errors, abstention coverage, latency, and operator disagreement. The 0.6 confidence threshold is an existing heuristic, not calibrated correctness. A candidate graduates only with a documented useful action and an operator-accepted advantage over the baseline; reporting no useful application is a valid result.
- Priority baseline is dependency eligibility plus existing deterministic queue order and stated roadmap direction; score only eligible tasks and compare pairwise ordering against operator choices. Grade baseline uses project grade definitions, scope and plan, plus source context from 0027; function complexity alone is not task size. Approval classification never authorizes pipeline changes.
- Retain reproducible inputs/results outside `/tmp` before claiming durable evidence: declare fixture/artifact scope first. Store request/options/prompt/model revisions and outcome links so 0030 can ingest them later without being required to run this research.

## Summary

Evaluate concrete TinyJev applications against simpler baselines and recommend evidence-supported service/skill usage.

## Log

- 2026-11-04 created: tinyjev application research
- 2026-11-04 scope add specs/tasks/0026-tinyjev-application-research.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 scope add specs/ideas.md — Draft scope for the requested independently developed CLI/MCP task set; refine crate paths before implementation
- 2026-11-04 set source User 2026-11-04: independent slim CLI and heavy MCP binary; application research, embedded storage, and operator-reviewed workflow learning
- 2026-11-04 set depends 0018-decide-runtime

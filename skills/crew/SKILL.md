---
name: crew
description: >
  Work as one agent in a specdev crew inside a herdr workspace — know your
  role, who the orchestrator is, which task you hold, and how to report.
  Draft: not bundled yet.
---

# Skill: crew — working in a multi-agent specdev workspace

**Purpose.** `specdev ws up` starts several agents side by side in one herdr workspace: an orchestrator that talks to the operator, plans, reviews, and commits, and workers (coder, tester, researcher on demand) that each do one kind of hands-on work. This skill tells an agent that it is one of them: how to find its role and name (`SPECDEV_SESSION`, the herdr pane it runs in), which task it was assigned and where that task's file is, what it may and may not touch (its task's scope; shared files belong to the orchestrator), and how it ends every turn with a short structured report instead of a transcript, so the crew stays coordinated with few tokens. Design: `specs/swarm.md` and `specs/herdr.md`; the content is written with the role templates (`specs/herdr.md`, build step 4).

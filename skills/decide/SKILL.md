---
name: decide
description: >
  Consult a local Jev-like decision model for small judgments — triage,
  priority, classification, routing, urgency or staleness checks — via
  `specdev decide`. Probabilities and confidence are always shown and
  decisions stay advisory. Experimental: log every use with its outcome to
  learn where the model genuinely helps.
---

# Skill: decide — local decision model at judgment points

**Experimental (2026-11).** This skill exists to discover where a local
decision model (Jev-like, running in-process through specdev) genuinely
helps an agentic workflow. Expect churn. The usage log below is the point —
without it, this is just vibes.

## When to use it

A **small judgment** — an answer a knowledgeable person could give in a few
seconds given the right context:

- triage: which bucket is this (bug, config, docs, usage)?
- priority: which of these items first?
- classify or route: who or what handles this?
- score: how urgent, risky, or large is this?
- freshness: does this text still match reality?

Not for: anything needing a reasoning chain, code generation, multi-step
logic, or exact recall. The model scores the options you give it in one
forward pass; it does not think out loud and cannot look anything up.

## How

1. Write the **state**: the text the judgment is about. Paste the relevant
   lines; short and concrete beats long and vague.
2. Write **questions** with two to seven named options, each with a one-line
   description. Phrase yes/no checks as two-option `choice` questions, not
   `noul` (statement-form yes/no is a known bias at small sizes).
3. Call it — a JSON request on stdin, answers on stdout:

   ```bash
   specdev decide --format toon <<'EOF'
   {
     "state": "issue #42: crash on startup when config file is missing",
     "questions": {
       "route": {
         "type": "choice",
         "instructions": "Where should this be fixed?",
         "criteria": {
           "parser": "loading and validating config",
           "install": "packaging and default files",
           "docs": "documentation of requirements"
         }
       },
       "severity": {
         "type": "score",
         "instructions": "How bad is this?",
         "criteria": ["cosmetic", "annoying", "broken for some users", "data loss"]
       }
     }
   }
   EOF
   ```

   `specdev decide` asks the running `specdev-server`; if it isn't running,
   the error says how to start it. Don't start it yourself unless the human
   asks. Prefer `--format toon` (as above): it carries the same
   probabilities in far fewer tokens — context is the budget.
   `--format text` (the default) gives one human-readable line per
   question; `specdev service status` shows whether the model is ready.

4. Read the answer: per question, `probabilities` per option, `top`, and
   `confidence`; `score` is the expectation when options are levels.

## Rules

- **Show, never act silently.** Report the probabilities (at least top and
  confidence) before branching on the answer. The human always sees what the
  model said.
- **Gate on confidence.** Below roughly 0.6, treat it as "no signal" and
  decide yourself.
- **Prose in, numbers out.** Send text, not counts. Keep line math and
  checkbox tallies in deterministic tools, and describe the outcome in words
  ("this draft has 11 plan steps across 9 files, past every limit") — on raw
  numeric state the model's answer barely moves.
- **Know the weak spots (zero-shot).** Coarse signals work well —
  stale-or-not, big-or-small, angry-or-calm. Rule nuances go wrong:
  project-specific semantics, multi-step policies, approval-versus-done
  distinctions. Distrust it on this project's own conventions.
- **Batch.** Related questions about the same state go in one request —
  every question is scored in the same forward pass, so batching is free.
- **Options can be dynamic.** `choice` takes up to 255 named options — build
  the list from the project's own items (task titles, file names, section
  names) when that is the natural shape of the question.

## Candidate decision points (the experiment menu)

Unproven candidates worth trying as they come up naturally. Any of them may
become a real check in specdev if the logs prove it — until then they are
just things to try and record:

- reading an approval quote: accept / conditional / reject / not_an_approval
- acceptance items: runnable_command / observable_behavior / vague
- content routing: does this bullet belong in ctx, overview, roadmap,
  ideas, or changelog?
- review text: approve / request_changes — compared with the transition
  actually taken
- block reasons: external_dependency / needs_human_decision /
  technical_obstacle / waiting (waiting is not blocked)
- an out-of-scope file: which open task's plan does it most plausibly
  belong to?

Log every result like any other use; note which candidates kept being
right. Those are the ones worth wiring into the tool.

## Log every use (the experiment)

After each decision, append one line to the project's decision log (a
`decisions.log`, task `## Findings`, or spec context — anywhere the human
will see it):

```
2026-11-01 | route issue #42 | parser (0.82, conf 0.73) | UNSURE
```

Mark `RIGHT`, `WRONG`, or `UNSURE` once the outcome is known — the human
confirms, or later evidence shows it. When `WRONG`, add a word on whether
the state or the options were at fault (fixable prompting) versus the model
simply being wrong there (a real limit). These lines decide whether this
skill graduates from experimental, and where fine-tuning would pay.

## Install

Installed with every other skill by `specdev skill install [--local]`.
Requires a `specdev` built with the default `service` feature and the separate server: `cargo install --path crates/server --features decide-metal`, then `specdev-server prepare` once (explicit model download) and `env SPECDEV_SERVER_DEVICE=metal specdev-server serve`. The server keeps the model loaded and serves every `specdev decide` call over a user-only Unix socket. Never treat a probability as task approval.

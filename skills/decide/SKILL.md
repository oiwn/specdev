---
name: decide
description: >
  Consult Jev (hosted, through specdev-server) for small judgments — triage,
  priority, classification, routing, urgency or staleness checks — via
  `specdev decide`. Probabilities and confidence are always shown and
  decisions stay advisory. Experimental: log every use with its outcome to
  learn where the model genuinely helps.
---

# Skill: decide — hosted Jev at judgment points

**Experimental (2026-11).** This skill exists to discover where a decision
model (Jev, hosted on OpenRouter and reached through `specdev-server`)
genuinely helps an agentic workflow. The server alone holds the API key; it
sends the request and returns probabilities. Expect churn. The usage log
below is the point — without it, this is just vibes.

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
request; it does not produce reasoning text and cannot look anything up.

## How

1. Write the **state**: the text the judgment is about. Paste the relevant
   lines; short and concrete beats long and vague.
2. Write **questions** with two to sixteen named options, each with a
   one-line description. Phrase yes/no checks as two-option `choice`
   questions so both sides are spelled out; `boolean` also works (the server
   sends it to the model as `noul`).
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

   `specdev decide` asks the running `specdev-server`, which sends the
   request to hosted Jev (a pinned model id) over its user-only socket; the
   key never leaves the server. If the server isn't running, the error says
   how to start it (`specdev service start`); without a key it says
   `decider_unconfigured`. Prefer `--format toon` (as above): it carries the same
   probabilities in far fewer tokens — context is the budget.
   `--format text` (the default) gives one human-readable line per
   question; `specdev service status` shows whether the decider is
   configured.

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
- **Batch.** Related questions about the same state go in one request: one
  server call, one cost line, and the model sees the questions together.
- **Options can be dynamic.** `choice` takes two to sixteen named options —
  build the list from the project's own items (task titles, file names,
  section names) when that is the natural shape of the question.

## Candidate decision points (the experiment menu)

Unproven candidates worth trying as they come up naturally. Any of them may
become a real check in specdev if the logs prove it — until then they are
just things to try and record:

- reading the user's reply to a draft or result: accept / conditional / reject / not_an_approval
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
Requires a `specdev` built with the default `service` feature and the separate server: `cargo install specdev-server`, put `OPENROUTER_API_KEY` in `.env` in the directory you start the server from, then `specdev service start`. The server keeps the key and sends every `specdev decide` call to hosted Jev over a user-only Unix socket. Never treat a probability as task approval.

---
name: code-health
description: >
  Keep code clean with evidence — run `specdev stats` for per-function
  complexity, nesting, and length; treat hotspots as candidates, not
  verdicts; derive which rules this project actually needs from its own
  distribution and pain, and retire rules that never catch anything.
  Experimental.
---

# Skill: code-health — stats-driven cleanliness, rules from evidence

**Experimental (2026-11).** The hypothesis: agents keep code clean more
reliably by reading measured hotspots and proposing project-specific rules
from evidence, than by applying generic lint opinion. Log what you propose
and what sticks.

## When to run stats

- **After implementing, before verify:** `specdev stats <the paths you changed>`
- **At review:** the diff's files first; hotspots you just introduced
  matter more than legacy ones.
- **Periodically:** `specdev stats` over the whole tree.
- **Whenever a file feels heavy** — measure before judging.

The stats come from `specdev-server`, which parses and caches them per
file: if the command says the server isn't running, start it with
`specdev service start`. Paths are relative to the current directory and
must be inside the project; hotspots print as `name:line`.

The command walks directories for `.rs` files (skipping `target/`), exits
0 on hotspots and parse errors, and gates nothing. Prefer `specdev stats --format toon` when reading the numbers
yourself: the same data in far fewer tokens — context is the budget. JSON
(`--format json`) is there for tooling that needs it.

## Reading the output

- `cc` — cyclomatic complexity: decision points (branches, match arms,
  boolean operators, `?`).
- `nest` — deepest chain of if/loop/match blocks.
- `len` — function span in lines.
- Defaults flag at cc 10 / nest 4 / len 60; a project can set its own in
  `specdev.toml` under `[stats.rust]`.

A hotspot is a **candidate, not a verdict**. Essential complexity exists —
parsers, state machines, protocol glue, generated code. Read the function
before proposing anything; complexity you can explain is often just the
shape of the problem.

## Deriving rules worth having (the point)

For each project:

1. **Baseline the tree.** Run stats once over the sources; note how many
   functions, the spread, and the top decile.
2. **Aim rules at pain, not aesthetics.** Which hotspots have caused real
   bugs, long reviews, or reverts? A threshold one notch above the honest
   95th percentile catches future outliers without nagging about the past.
3. **Propose at most two or three rules, with the evidence quoted.** For
   example: "warn at cc 15 — the tree's 98th percentile is 14, and the two
   functions over 30 caused the last two regressions." Write agreed rules
   into the project's `specdev.toml` `[stats.rust]`.
4. **Re-check after big changes; revise instead of accumulating.** A rule
   that has flagged only false positives for a month gets retired.

## Rules for this skill

- Stats never blocks; neither do you. Propose, don't refuse — the human
  decides what becomes a rule.
- Complexity is a smell, not a sin. Sometimes the fix is a comment or a
  better name, not a refactor.
- Prefer deleting or splitting code you are already touching over drive-by
  refactors of cold paths. Note cold hotspots in the project's cleanup
  notes instead of fixing them mid-task.
- Log each proposal and whether it was accepted — same one-line format as
  the decide skill (`date | proposed rule for X | accepted/rejected`).
  These lines decide whether this skill graduates.

## Install

Installed with every other skill by `specdev skill install [--local]`.
Needs a `specdev` built with the default `service` feature and a running
`specdev-server` (`cargo install specdev-server`, then
`specdev service start`).

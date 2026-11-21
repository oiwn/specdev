# Track: insights

## Goal

Turn the 2026-11-16 `~/.specdev` call-log analysis into a skill (and, where cheap, CLI messages) that guides agents to the right command on the first try. Success is measurable: the next month's `calls-*.jsonl` should show `task advance` and `task done` failure rates far below the 30%/39% measured in November.

## Failures

Evidence: `~/.specdev/logs/calls-2026-11.jsonl`, 420 records (409 CLI, 11 server HTTP), 2026-11-11 to 2026-11-16. Usage split: one external project 363 calls, specdev 39, two small projects 7; roughly 63 working bursts at 50-100 calls/day.

- Overall 47/409 CLI calls failed (11.5%). Every failure was a refusal or gate - no corrupted state, no `log-mismatch`. The pipeline's failure mode is friction, not damage.
- `task advance` 19/64 failed (30%): 9 × `--to approval` from draft (illegal; draft only advances to ready); 5 × safety-net refusals (mostly `scope-empty`); 3 × missing `## Review`; 1 × unticked Plan boxes; 1 × second task already in progress.
- `task done` 9/23 failed (39%): 6 × task not in approval - three of those were `--approval WONTDO` probes on 11-12 before `task drop` was discovered on 11-13 via `--help`; 2 × missing one-line `## Summary`; 1 × batch blocked by one unready task.
- `task scope` 3/89 failed: 2 × batch `add` of ~15 paths missing `--reason`; 1 × "already in scope" hard error instead of a no-op.
- `fmt` 3 failures: agents pass a directory (`fmt specs`) or archived files (`specs/tasks/done/*`); both are outside fmt's file set (`specs/*.md`, open task files, open tracks).
- `check` 7/80 failed, but the call log records only `check failed: N error(s)` - the most common failure is not analyzable from the log itself.
- Worst incident (11-16 02:04-02:26): closing two stale, operator-accepted draft tasks took 16 failed calls in 22 minutes - draft-exit refusals, `scope-empty` refusals, `scope add` without `--reason`, the `## Review` gate, missing `## Summary` - and one burst re-fired 8 identical failing commands within one second without reading the errors.
- The 0.5 service is unused: 0 `decide` calls, 3 `stats` calls (1 failed: server not running), 11 HTTP requests total, and a Metal-loaded server (0.2.0, started 11-12) idle ever since.
- Approval-string drift: 6 closes used the formal `Accepted <id>: ...`; casual strings were recorded verbatim twice (`Ok done! let's close both.`, `Accept <id> and <id> as "done"`), and `WONTDO` appeared as an approval string in the probes.

### Follow-up 2026-11-21

Evidence: the same file, records 421-1025 (580 CLI, 25 server HTTP), 2026-11-16 to 2026-11-21, before any unit of this track landed. Usage spread out: the main external project fell to 40% of calls, specdev's own use grew to 156 calls, and a new project onboarded with 134 calls and 2 failures.

- **Friction halved without skill changes.** Overall 31/580 failed (5.3%, down from 11%); distinct mistake bursts 27 → 18. `task advance` 14/100 (30% → 14%), `task done` 1/20 (39% → 5%), `check` 2/133. The draft-exit and `WONTDO` failures are gone.
- **Stage-by-stage walks are the main friction now.** Plain `advance` 85 calls vs `--to approval` 9 (28 in the baseline). 23 bursts chained 2-5 `advance` calls on one task within a second; 5 of them kept firing after a refusal (4 × "one task at a time", 2 × missing `## Review`). About 11 of the 14 `advance` failures come from these chains. The installed skill already had the one-call-walk paragraph.
- **Batched calls multiply one mistake.** 6 × `task scope add <id> <path>` (arguments swapped) fired within 20 ms, then the same 6 correctly; 2 more `scope add` calls without `--reason`. That is why `task scope` reads 8/72 failed: one mistake, not a trend.
- **`decide` got its first real use.** 17 calls triaged a backlog (keep/close/drop, matters for a demo yes/no) at ~105 ms each warm, 9.3 s cold; 1 call picked the next task; 2 failed with 422 `expected 2 to 16 criteria` (too many options). The call log stores the request but not the answer, and no RIGHT/WRONG/UNSURE outcomes were recorded, so these uses can't be scored.
- **Approval strings drifted further.** One project now closes with `Approved: <what was verified>` (11 closes), plus `Done` and `sketch done, but will need to polish`; 5 closes used the formal `Accepted <id>: ...`.
- **The TUI is the human surface.** 28 `tui` sessions across 5 projects, open up to 27 hours; one failed from a stale binary, plus typos (`specdev specdev tui`, `tasks list`).
- **Missing move:** an agent tried `advance --to draft` from approval and from fix to send a task back to planning; no transition allows it.
- `check` failures still log only `check failed: N error(s)`.

## State

- The analysis and its evidence live in this track's Failures section; raw data stays in `~/.specdev/logs/` (monthly files, JSONL).
- `skills/SKILL.md` already documents the close-out sequence, `task drop`, and the one-call walk - the failures are teachability gaps, not missing features.
- specdev 0.5.1 is installed and dogfooded; the `specdev-service` track is waiting on the operator's review/commit/publish step.
- The 2026-11-21 follow-up moved the priority: close-out failures mostly went away on their own; stage-by-stage `advance` chains are now the top source.

## Decisions

- Recorded as a track (operator choice, 2026-11-17) rather than `specs/ideas.md`: the skill work is a sequence of changes, not an idea.
- Skill text first, CLI messages second: every failure above is already answered somewhere in the skill or the error text; the fix is putting the answer where the agent looks at failure time.
- Not chasing: the mistyped `service status` command and `--help` probes - cheap discovery, not failure loops.
- **Project names stay out of this track** (operator, 2026-11-21): the repo is public; describe external projects generically.

## Units

### one-call walks

Goal: agents reach approval with one `advance --to approval` and stop at the first refusal instead of chaining plain `advance` calls. Write the Plan when this unit becomes current.

Candidate changes: put the walk first in the pipeline section, before the stage list, so agents see it before they see stages; one sentence: "read each refusal before the next state command; never chain state commands with `;` or in parallel"; a CLI hint when a plain `advance` lands in implement, verify, or review and the next gates already pass ("use `--to approval` to walk the rest").

Test case: the 2026-11-21 chains - an agent following the new text should move a finished task to approval in one call.

### skill close-out recipes

Goal: kill the two worst failure sources - draft-exit refusals and done-not-in-approval - by restructuring the skill's pipeline guidance into explicit recipes.

Plan:

- [ ] Add a "closing stale tasks" recipe: operator accepts a stale/draft task → either walk it properly (`task approve` → plain `advance` → ... → `advance --to approval` → `## Summary` → `task done`) or `task drop --reason ...`; `--to approval` never works from draft.
- [ ] Add a one-line chooser next to the pipeline: drop = will not be done; block = real obstacle; done = delivered and accepted.
- [ ] State plainly in the one-call-walk bullet: the walk works from ready onward; from draft the only move is plain `advance` (to ready) after `task approve`.
- [ ] Add a pre-flight sentence for `task done`: stage approval + one-line `## Summary` + `--approval "<formal string>"`; anything else refuses.

Notes: keep the recipes shorter than the prose they replace - restructure, don't layer. The 11-16 worst incident is the test case: an agent following the new text should close both tasks in ≤ 4 commands each. Lower priority since the follow-up: `task done` failures fell to 1/20; the formal-string drift is what remains.

### skill first-try mechanics

Goal: remove the small repeated misses: `scope add --reason` omissions, `fmt` file-set confusion, and blind retries. Write the Plan when this unit becomes current.

Constraints: fold into existing bullets where possible; the skill is embedded via `include_str!`, so acceptance must reinstall the local skill (`specdev skill install --local`) or `check` reports it stale.

### cli messages that name the fix

Goal: make the top refusals self-healing so even agents that skip the skill recover in one step. Write the Plan when this unit becomes current.

Candidate changes: the draft-exit refusal prints the two-step fix (`task approve`, then plain `advance`); `task done` on a task that was never implemented suggests `task drop`; `scope add` of an in-scope path becomes a warning no-op; `scope add <id> <path>` (swapped order) names the right order; the call log records failed `check`'s diagnostic codes.

Constraints: message and logging changes only - no gate-semantics changes; each message change ships with a test asserting the hint text.

### service usage story

Goal: the 0.5 service had zero real usage in the first 6 days; either the operator commits to dogfooding `decide`/`stats` or the docs and release notes position the server as opt-in. Operator decision; may close as "documented as opt-in".

Update 2026-11-21: `decide` got its first real use (backlog triage, 18 successful calls). Before it can be judged, the uses need outcomes: either the call log records the decision returned, or the decide skill's RIGHT/WRONG/UNSURE log gets followed. The 422 on more than 16 options could name the fix (split into rounds).

## Acceptance

- [ ] `cargo fmt --check && cargo build && cargo test && cargo clippy --all-targets -- -D warnings`
- [ ] `specdev check`
- [ ] `specdev skill install --local && specdev skill check` (units touching `skills/SKILL.md`)

## Learned

- 2026-11-16: gates held under agent pressure - 47 failures, all refusals, zero corrupted state across 409 calls.
- 2026-11-16: usage is real and mostly external - one external project drives 89% of calls; `task scope` (89), `check` (80), `task advance` (64) are the workhorses; medians ≤ 100 ms.
- 2026-11-16: the service stack served zero decisions - `decide` 0 calls, `stats` 3, server idle since 11-12.
- 2026-11-21: failure rate halved (11% → 5.3%) with no skill changes; a new project onboarded with 2 failures in 134 calls. Agents improve with use, so compare like periods before crediting a fix.
- 2026-11-21: agents batch shell calls - chained or parallel specdev commands within milliseconds - so one wrong assumption fails 4-6 times before the agent reads an error.
- 2026-11-21: `decide` answers in ~105 ms warm, 9.3 s cold.

## Checkpoints

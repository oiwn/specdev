# Track: insights

## Goal

Turn the 2026-11-16 `~/.specdev` call-log analysis into a skill (and, where cheap, CLI messages) that guides agents to the right command on the first try. Success is measurable: the next month's `calls-*.jsonl` should show `task advance` and `task done` failure rates far below the 30%/39% measured in November.

## Failures

Evidence: `~/.specdev/logs/calls-2026-11.jsonl`, 420 records (409 CLI, 11 server HTTP), 2026-11-11 to 2026-11-16. Usage split: theorb 363 calls, specdev 39, dotfiles 5, opencode config 2; roughly 63 working bursts at 50-100 calls/day.

- Overall 47/409 CLI calls failed (11.5%). Every failure was a refusal or gate - no corrupted state, no `log-mismatch`. The pipeline's failure mode is friction, not damage.
- `task advance` 19/64 failed (30%): 9 × `--to approval` from draft (illegal; draft only advances to ready); 5 × safety-net refusals (mostly `scope-empty`); 3 × missing `## Review`; 1 × unticked Plan boxes; 1 × second task already in progress.
- `task done` 9/23 failed (39%): 6 × task not in approval - three of those were `--approval WONTDO` probes on 11-12 before `task drop` was discovered on 11-13 via `--help`; 2 × missing one-line `## Summary`; 1 × batch blocked by one unready task.
- `task scope` 3/89 failed: 2 × batch `add` of ~15 paths missing `--reason`; 1 × "already in scope" hard error instead of a no-op.
- `fmt` 3 failures: agents pass a directory (`fmt specs`) or archived files (`specs/tasks/done/*`); both are outside fmt's file set (`specs/*.md`, open task files, open tracks).
- `check` 7/80 failed, but the call log records only `check failed: N error(s)` - the most common failure is not analyzable from the log itself.
- Worst incident (0076/0083, 11-16 02:04-02:26): closing two stale, operator-accepted draft tasks took 16 failed calls in 22 minutes - draft-exit refusals, `scope-empty` refusals, `scope add` without `--reason`, the `## Review` gate, missing `## Summary` - and one burst re-fired 8 identical failing commands within one second without reading the errors.
- The 0.5 service is unused: 0 `decide` calls, 3 `stats` calls (1 failed: server not running), 11 HTTP requests total, and a Metal-loaded server (0.2.0, started 11-12) idle ever since.
- Approval-string drift: 6 closes used the formal `Accepted <id>: ...`; casual strings were recorded verbatim twice (`Ok done! let's close both.`, `Accept 0076 and 0083 as "done"`), and `WONTDO` appeared as an approval string in the probes.

## State

- The analysis and its evidence live in this track's Failures section; raw data stays in `~/.specdev/logs/` (monthly files, JSONL).
- `skills/SKILL.md` already documents the close-out sequence, `task drop`, and the one-call walk - the failures are teachability gaps, not missing features.
- specdev 0.5.0 is installed and dogfooded; the `specdev-service` track is waiting on the operator's review/commit/publish step.

## Decisions

- Recorded as a track (operator choice, 2026-11-17) rather than `specs/ideas.md`: the skill work is a sequence of changes, not an idea.
- Skill text first, CLI messages second: every failure above is already answered somewhere in the skill or the error text; the fix is putting the answer where the agent looks at failure time.
- Not chasing: the mistyped `service status` command and `--help` probes - cheap discovery, not failure loops.

## Units

### skill close-out recipes

Goal: kill the two worst failure sources - draft-exit refusals and done-not-in-approval - by restructuring the skill's pipeline guidance into explicit recipes.

Plan:

- [ ] Add a "closing stale tasks" recipe: operator accepts a stale/draft task → either walk it properly (`task approve` → plain `advance` → ... → `advance --to approval` → `## Summary` → `task done`) or `task drop --reason ...`; `--to approval` never works from draft.
- [ ] Add a one-line chooser next to the pipeline: drop = will not be done; block = real obstacle; done = delivered and accepted.
- [ ] State plainly in the one-call-walk bullet: the walk works from ready onward; from draft the only move is plain `advance` (to ready) after `task approve`.
- [ ] Add a pre-flight sentence for `task done`: stage approval + one-line `## Summary` + `--approval "<formal string>"`; anything else refuses.

Notes: keep the recipes shorter than the prose they replace - restructure, don't layer. The 0076/0083 incident is the test case: an agent following the new text should close both tasks in ≤ 4 commands each.

### skill first-try mechanics

Goal: remove the small repeated misses: `scope add --reason` omissions, `fmt` file-set confusion, and blind retries. Write the Plan when this unit becomes current.

Constraints: fold into existing bullets where possible; the skill is embedded via `include_str!`, so acceptance must reinstall the local skill (`specdev skill install --local`) or `check` reports it stale.

### cli messages that name the fix

Goal: make the top refusals self-healing so even agents that skip the skill recover in one step. Write the Plan when this unit becomes current.

Candidate changes: the draft-exit refusal prints the two-step fix (`task approve`, then plain `advance`); `task done` on a task that was never implemented suggests `task drop`; `scope add` of an in-scope path becomes a warning no-op; the call log records failed `check`'s diagnostic codes.

Constraints: message and logging changes only - no gate-semantics changes; each message change ships with a test asserting the hint text.

### service usage story

Goal: the 0.5 service has zero real usage in 6 days of logs; either the operator commits to dogfooding `decide`/`stats` or the docs and release notes position the server as opt-in. Operator decision; may close as "documented as opt-in".

## Acceptance

- [ ] `cargo fmt --check && cargo build && cargo test && cargo clippy --all-targets -- -D warnings`
- [ ] `specdev check`
- [ ] `specdev skill install --local && specdev skill check` (units touching `skills/SKILL.md`)

## Learned

- 2026-11-16: gates held under agent pressure - 47 failures, all refusals, zero corrupted state across 409 calls.
- 2026-11-16: usage is real and mostly external - theorb drives 89% of calls; `task scope` (89), `check` (80), `task advance` (64) are the workhorses; medians ≤ 100 ms.
- 2026-11-16: the service stack served zero decisions - `decide` 0 calls, `stats` 3, server idle since 11-12.

## Checkpoints

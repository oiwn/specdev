---
id: 0046-agent-mailbox-research
status: dropped
scope: []
created: 2026-11-17
source: specs/ideas.md Mailbox for agent swarms; operator 2026-11-17
---
# Task: agent mailbox research

## Plan

- [ ] Evidence: how parallel agents on one project collide today (call log sessions, worktrees, subagents); which collisions a mailbox would have prevented
- [ ] Survey existing approaches to agent-to-agent coordination (shared files, lock or claim files, issue comments, harness-specific team features) and what each assumes about the harness
- [ ] Decide the open points below and record them in Findings: agent naming, claims and their expiry, storage (JSONL under `~/.specdev/mail/` vs the server store), unread cursor, retention, human posting, relation to tracks
- [ ] Propose the command surface and the skill rules for when agents post and read; split implementation into follow-up tasks after operator review

## Acceptance

- [ ] Findings answer each open point with a recommendation and its evidence
- [ ] Findings state whether to build it, and if so the first implementation task's plan
- [ ] specdev check

## Context

Moved from `specs/ideas.md` (operator 2026-11-14, research requested 2026-11-17). Several agents on one project (parallel sessions, worktrees, subagents) can't see each other: they collide on files, redo each other's work, or wait on a human to relay news. A mailbox is a shared, append-only message board per project. specdev stays a tool, not an orchestrator: it never launches or wakes agents; agents post and read when the skill tells them to (session start, before taking a task, at checkpoints, before touching a file outside their scope).

- **Commands sketch:** `specdev mail post "<text>" [--task <id>] [--track <slug>] [--kind note|claim|done|question|answer]`; `specdev mail read [--since <time>] [--unread] [--task <id>]`; `--format json|toon` like every command. Text is one line, like log entries.
- **Message:** time, author (the caller's session, e.g. worktree path or a `SPECDEV_AGENT` name), kind, optional task/track link, text, and an id so an answer can point at a question.
- **Claims** are the main use: "I'm on 0074", "editing crates/db-repo/src/stage.rs". `check` could warn when the active task's changed files overlap another agent's open claim, the way `out-of-scope` names the owning task today.
- **Storage:** outside git, so messages don't show up in diffs or need commits, and all worktrees of one repo share them. Either a plain JSONL file under `~/.specdev/mail/` keyed by the canonical project root (no server needed, file lock on append), or the server's per-project store when it runs. Start with the file; the CLI already writes the call log there.
- **Unread state:** a per-session cursor (last id read), so `read --unread` shows only news; `status` and `task show` print a one-line "3 unread messages" nudge.
- **Retention:** messages expire (e.g. 7 days) or the operator clears them; decisions that matter move into specs, as with any finding — the mailbox is chatter, not memory.
- **Open:** how to name an agent stably without assuming a harness; whether claims need an expiry or an explicit `mail release`; whether the human posts through the same command; privacy if the server store ever becomes remote; how this relates to tracks (one track worked by several agents is the likely first real use).

## Log

- 2026-11-17 created: agent mailbox research
- 2026-11-17 set source specs/ideas.md Mailbox for agent swarms; operator 2026-11-17
- 2026-11-22 dropped: resolved: mailbox not needed yet; parked in specs/mailbox.md

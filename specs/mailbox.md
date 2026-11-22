# Mailbox (parked)

A shared, append-only message board per project for several agents. **Not needed yet** (operator 2026-11-22); research task 0046 was dropped as resolved. This file keeps everything known so far, for when the need shows up.

## Why not now

- Phase 0 (tasks 0052, 0053) ran a full crew with no mailbox:
  - delivery is `herdr agent prompt`;
  - wake-up is `herdr agent wait`, with nothing polling;
  - reports are task-file sections (`## Findings`, `## Test report`), read by the orchestrator (`specs/herdr.md`, Phase 0 trial).
- Nothing in phase 0 went wrong that a mailbox would have prevented. The failures were delivery timing and wait states, which herdr handles.
- The next real gap is parallel tasks (`specs/swarm.md` phase 2): who owns which task or file. That's an `owner` field plus `task claim|release` in frontmatter, not a message store.

## When it would be needed

- Agents that don't share one herdr session: several sessions, worktrees run outside herdr, or other machines.
- An audit trail across tasks and agents (who did what, Jev cost per day), if task logs stop being enough.
- Questions and answers between workers without the orchestrator relaying them, if relaying turns out to be a bottleneck.

## Design so far (from 0046 and `specs/swarm.md`)

- **Commands:**
  - `specdev mail post "<text>" [--task <id>] [--track <slug>] [--kind note|claim|done|question|answer]`;
  - `specdev mail read [--since <time>] [--unread] [--task <id>]`, and later `mail wait`;
  - `--format json|toon` like every command;
  - text is one line, like log entries.
- **Message:** time, author (the caller's session, such as `SPECDEV_SESSION` or a worktree path), kind, an optional task or track link, the text, and an id so an answer can point at its question.
- **Claims** are the main use ("I'm on 0074", "editing `src/stage.rs`"). `check` could warn when the active task's changed files overlap another agent's open claim, as `out-of-scope` names the owning task today. Open: expiry or an explicit `mail release`.
- **Unread state:** a cursor per session (the last id read). `status` and `task show` print a one-line "3 unread" nudge.
- **Retention:** messages expire (about 7 days) or the operator clears them. Decisions that matter move into specs; the mailbox is chatter, not memory.
- **Agents post and read when the skill says so:** at session start, before taking a task, at checkpoints, and before touching a file outside their scope. specdev never wakes agents.

## Storage options

- **A JSONL file** under `~/.specdev/mail/`, keyed by the canonical project root, with a file lock on append. It needs no server, every worktree shares it, and it stays out of git. This is the simplest start.
- **The specdev-server store,** when the server runs.
- **SurrealDB cloud** (the 2026-11-21 plan in `specs/swarm.md`):
  - candidates: Earth (serverless; free tier 3M requests, 10 GB, 100 database hours a month), Cloud Start, and Agent Memory;
  - unknowns: how database hours are counted, live queries on Earth, request size limits, and the client's binary size with only the remote protocol;
  - discipline: the server batches writes and caches reads; mail commands fail softly offline, and task files keep working.

## Open points

- A stable agent name without assuming a harness (`SPECDEV_SESSION` works inside herdr, but outside it?).
- Whether the human posts through the same command.
- Privacy, if the store ever becomes remote.
- Relation to tracks: one track worked by several agents is the likely first real use.

## Side notes (operator questions 2026-11-22)

- **Jev and an OpenRouter key:** only for the phase 4 cloud Jev probe (`specs/swarm.md`, Decisions model), not for a mailbox. The key would live with specdev-server and never with the agents.
- **rig-rs:** not needed. Jev's Decisions and System One endpoints aren't chat completions, and specdev never generates text. One typed HTTP call from the server is enough.

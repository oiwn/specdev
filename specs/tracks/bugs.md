# Track: bugs

## Goal

Collect bugs found in real use, one unit each, with how it was seen, the cause when known, and the fix to make. Each unit becomes a stored task when it is picked up.

## State

- Open: 1 (unit 1).

## Decisions

- One unit per bug: what was seen (a measured fact), the cause (from the code), and the proposed fix. A hypothesis is labelled as one.

## Units

### 1. `task next` advises from an empty file graph when the sync fails

- **Seen (2026-12-16, first parallel batch):** the running specdev-server was an older build without `POST /tasks/{id}/files`. `specdev task next` printed one `files of <id> not synced: … no such route` warning per open task, then `can start together: nbx4, qnon, 54e5, boum`, although nbx4 and boum both plan to change `src/tui/`. After a server restart the same call said `can start together: nbx4, 54e5` and held back qnon and boum, which was correct. `task conflicts` failed outright on the old server (`no such task: conflicts`).
- **Cause:** `files::sync_open` (`src/task/files.rs`) warns when a sync fails and falls back to the stored set (`GET /tasks/{id}/files`). When that read fails as well, the task is left out of the map, and `next` (`src/task/next.rs`) reads a missing entry as "no files", so it finds no overlaps.
- **Fix:** when a task's files are unknown (sync and read both failed), `next` must not claim tasks can start together. Either refuse with one error that names the cause (`specdev-server has no file routes; restart it after installing`) or list those tasks under a separate `files unknown: <ids>` line, never in a group. Collapse the per-task warnings into one when they share a cause (as the missing-repo case already does). Test with the fake server returning 404 on the files routes.
- **Related:** 54e5 (`service restart`, stale-server line) makes the old-server case rarer, but doesn't fix the advice.

## Acceptance

- Each unit is fixed with a test, or dropped with a reason.

## Learned

## Checkpoints

# Examples: Spec Editing, Stored Tasks, and Compression

## Example 1: A stored task from draft to done

Start the service, create a draft from the project's section template, and read the assigned id and version. Tasks belong to the current project.

```sh
specdev service start
specdev task new "Fix empty captions" --slug fix-empty-captions --kind bug --source "user report" --scope src/caption.rs --scope tests/caption.rs
specdev task show k7f3
```

In this example the project has only the default required sections and no default Acceptance items. The body starts with empty `## Plan` and `## Acceptance` sections at version 1. Fill them with exact-match edits. Repeat `--old`/`--new` pairs for several changes; each old string must match exactly once, and pairs apply in order.

```sh
specdev task edit k7f3 --version 1 \
  --old '## Plan' --new '## Plan

- [ ] Add a regression test
- [ ] Fix the empty caption' \
  --old '## Acceptance' --new '## Acceptance

- [ ] `cargo test caption`'
```

The edit returns version 2. Present the draft and end with: "To approve, confirm: `Approved k7f3: fix empty captions; scope src/caption.rs, tests/caption.rs.`" After the user confirms, record their exact string, move to ready, then start implementation before touching code.

```sh
specdev task approve k7f3 --note "Approved k7f3: fix empty captions; scope src/caption.rs, tests/caption.rs."
specdev task advance k7f3
specdev task advance k7f3
```

The first advance enters ready; the second enters in-progress/implement. Implement inside scope, ticking each Plan item by its 1-based position. Run the Acceptance command and tick it only after it passes.

```sh
specdev task tick k7f3 Plan 1
specdev task tick k7f3 Plan 2
specdev task advance k7f3
cargo test caption
specdev task tick k7f3 Acceptance 1
```

Now in verify, add a written Review. Read the current version from `task show` or the previous write; here it is 9.

```sh
specdev task edit k7f3 --version 9 \
  --old '## Acceptance

- [x] `cargo test caption`' \
  --new '## Acceptance

- [x] `cargo test caption`

## Review

The diff adds the regression test and fixes the empty caption within scope.'
```

Add the one-line Summary that will become the CHANGELOG entry. This edit returns version 11.

```sh
specdev task edit k7f3 --version 10 \
  --old 'The diff adds the regression test and fixes the empty caption within scope.' \
  --new 'The diff adds the regression test and fixes the empty caption within scope.

## Summary

Empty captions now show their text.'
```

One advance walks verify → review → approval and checks both gates. Present the result and end with: "To accept, confirm: `Accepted k7f3: empty captions now show their text.`" After confirmation, preview the close, close it, and reconcile `ctx.md`.

```sh
specdev task advance k7f3 --to approval
specdev task done k7f3 --approval "Accepted k7f3: empty captions now show their text." --dry-run
specdev task done k7f3 --approval "Accepted k7f3: empty captions now show their text."
specdev check
```

`task done` records acceptance, closes the task in the store, and writes the CHANGELOG entry. Set `Active task: k7f3` while it is active; after close, point `ctx.md` at the next task or reset it to the header.

## Example 2: An edit that applies an instruction and answers dialogue

A draft body at version 4 contains these adjacent lines in `## Plan`:

- Add `--json` output to `report`.
- Cache results in `~/.cache/tool`.
- ``^^^ drop the cache, not needed yet``
- Document the flag in README.
- ``^^^ should the flag be `--format json` instead?``

The first remark is an instruction: remove it and its obsolete step. The second is dialogue: preserve the question and add an adjacent answer. One versioned edit does both.

```sh
specdev task edit k7f3 --version 4 \
  --old '- [ ] Cache results in `~/.cache/tool`
^^^ drop the cache, not needed yet
' \
  --new '' \
  --old '^^^ should the flag be `--format json` instead?' \
  --new '^^^ should the flag be `--format json` instead?
&&& Yes: reuse the existing global flag so every command has one convention.'
```

Report: "Applied: dropped the cache step. Answered: flag naming. Open: your agreement on `--format json`." If the user later confirms the dialogue, compress the resolved pair into the Plan during draft approval.

## Example 3: A refused gate and the correct recovery

A task is in verify with one unticked Acceptance item. This command is refused:

```sh
specdev task advance k7f3 --to review
```

The diagnostic says: "1 of 1 `## Acceptance` items unticked". Run the missing command, then tick the item and retry once.

```sh
cargo test caption
specdev task tick k7f3 Acceptance 1
specdev task advance k7f3 --to review
```

If the command fails, do not tick it. Move to fix with `specdev task advance k7f3 --to fix`, repair the failure, and verify again. The same pattern applies to unticked Plan items before verify, missing Review prose before approval, and unticked Manual checks or a missing Summary before done.

A draft → ready refusal names its own remedy: resolve open `^^^` remarks with `task edit`, record the user's confirmed draft string with `task approve --note`, compress resolved dialogue, then advance. Never bypass a gate by changing state some other way.

## Example 4: A remark in a spec file

For a file-based spec, make a surgical edit rather than a task command.

- **Before:** under `## Next Steps`, keep `^^^ Should we use JWT or session cookies here?`
- **After:** keep that question and add the adjacent line `&&& Session cookies: rotation and revocation are simpler here, and httpOnly plus sameSite is sufficient.`
- **While waiting:** if the answer needs a user decision, leave the `^^^` open and ask in conversation. Don't invent an `&&&`.

An applied instruction needs no answer marker. For example, remove `^^^ drop the cache, not needed yet` and delete the obsolete cache step; the edit itself is the answer.

## Example 5: Compression after approval

**Before compression**, a resolved exchange sits next to the decision it explains:

- `^^^ What format are the CSV files in?`
- `&&& Standard RFC 4180 CSV with UTF-8 encoding, semicolon delimiters, and a header row.`
- `^^^ Should we validate before or after import?`
- `&&& Validate before import; reject the batch and log failing rows.`

**After compression**, the decisions remain next to the import description:

- Import CSV files from the legacy system. Files use standard RFC 4180 format with UTF-8 encoding, semicolon delimiters, and a header row.
- Validate before import: reject the entire batch if any row fails, and log failing rows for manual review.

For a stored task, make that replacement with `task edit`. For a spec, edit surgically. Approving a draft authorizes compression of that task's resolved dialogue; a general rewrite request does not.

## Example 6: Partial compression

- **Before:** `^^^ REST or GraphQL?` is answered with `&&& REST; the API is small and well-defined.` A second remark, `^^^ Should the API be versioned?`, is answered with `&&& Yes, URL-based versioning.` A third remark, `^^^ What about rate limiting?`, has no answer.
- **After:** write "REST API with URL-based versioning; the surface is small and well-defined." Keep `^^^ What about rate limiting?` unchanged.

Compress resolved pairs only. Never move them into a detached Q&A transcript.

## Example 7: Routing a cluttered ctx.md

A design task has accumulated scope, deferred ideas, roadmap pointers, and SurrealDB gotchas. Route each piece instead of rewriting everything into a longer `ctx.md`.

- **Before:** the context includes a portal overview plan, a v1.9 roadmap pointer, deferred content and chart ideas, and database quirks.
- **After in `ctx.md`:** keep `# Current Task Context: portal overview page (v1)`, `State: in progress`, the two current Plan checkboxes, the date-window context, and `## Next` with the immediate query work.
- **In `roadmap.md`:** keep the separate v1.9 daily-digest item.
- **In `ideas.md`:** keep generated daily content and charts as uncommitted possibilities.
- **In `overview.md`:** keep the durable SurrealDB quirks.

If the work is a stored task instead, `ctx.md` needs only the focus, `Active task: k7f3`, and `## Next`. Keep its Plan and scope in the store.

## Example 8: A long note made readable

- **Before:** one bullet combines the e2e harness, deterministic assertions, scenarios, CI schedule, cost concerns, and a reliability spike.
- **After:** lead with **LLM e2e tests**, then nest **Scenarios**, **CI**, and **Next**. State that CI is **not required**, and make the next step a local spike *run 3 times*.

Nothing is cut. The highlighted words tell the story, and each decision is easy to find.

## Example 9: Feedback adds a requirement

Task `k7f3` is in approval. The user says, "headings look good, but translate the pagination too".

- Treat that as a revision, not acceptance: `specdev task advance k7f3 --to fix`. A review/approval → fix move does not consume a repair attempt.
- Add the pagination step with `task edit`. If it touches new paths, run `specdev task scope k7f3 add <paths>... --reason "pagination labels"` before editing them.
- Replace stale Findings or Review prose instead of appending a paragraph per round.
- Verify, review, return to approval, and show the result again.

## Example 10: Batch acceptance before the PR commit

Tasks `k7f3`, `a2b3`, and `c4d5` are in approval. Present one string naming all three: `Accepted k7f3, a2b3, c4d5: new app icon; counter links open the filtered list; abbreviations expand on hover.` A clear yes confirms that exact batch.

Preview every task before closing any:

```sh
specdev task done k7f3 a2b3 c4d5 --approval "Accepted k7f3, a2b3, c4d5: new app icon; counter links open the filtered list; abbreviations expand on hover." --dry-run
```

The preview reports that `a2b3` still has its `zh-CN mobile layout` Manual check. Ask once: "Did you check the zh-CN mobile layout, or waive it?" If the user says "skip it", add `— waived by user: "skip it"` with `task edit`, tick that Manual check, then close the batch.

```sh
specdev task tick a2b3 "Manual checks" 1
specdev task done k7f3 a2b3 c4d5 --approval "Accepted k7f3, a2b3, c4d5: new app icon; counter links open the filtered list; abbreviations expand on hover."
specdev check
```

Tell the user the worktree passes the repo's checks and is ready for them to commit. Specdev does not commit, merge, or deploy.

## Example 11: A required check fails after it looked done

A focused test passed, but the full Acceptance command `cargo test --workspace --all-features` fails in verify.

- Run `specdev task advance k7f3 --to fix`; verify → fix counts as a repair attempt.
- Fix the failure, rerun the *full* command, then tick it.
- If the repair budget is exhausted, the task becomes blocked. Stop and let the user decide its next move.
- If the repo's default Acceptance omitted the command, add it to `[acceptance] default` in `specdev.toml` when that config change is in scope.

## Example 12: A defect found after close

Task `k7f3` is done and the user reports a broken sitemap link. Don't reopen it.

- Create a follow-up with `specdev task new "Fix the sitemap link" --slug fix-sitemap-link --kind bug --source "user report"`.
- Read the new task's version, then run `specdev task link <new-id> depends k7f3 --version N`.
- Keep the original task done; the follow-up owns the repair and its acceptance.

## Example 13: Checking a spec change

A task rewrites login behavior in `specs/auth.md`. Text searches cannot prove the design is right.

- **Bad Acceptance:** `grep` for `httpOnly`, `revoke`, and the absence of `JWT`.
- **Good Acceptance:** `specdev check` plus the repo's real checks.
- **Manual checks:** `specs/auth.md`, sessions: logins use `httpOnly` session cookies and JWT is gone; `specs/auth.md`, logout: logout revokes the session on the server.

Each Manual check names where to look and what must be true. A person checks the meaning; the commands check the repository.

## Example 14: Snippets, not implementation

A task adds a rate limiter. Don't paste the function body and its tests into the body.

- Record the decision: a token-bucket `Limiter`, one per client.
- If useful, record only the type and signature: `pub struct Limiter { rate: f64, burst: f64, last: Instant }` and `pub fn allow(&mut self, now: Instant) -> bool;`.
- Describe tests in one line each: a full bucket allows `burst` calls and then rejects; tokens refill at `rate` and never exceed `burst`.

The reviewer sees the design at a glance, and the implementation exists in one place: the repo.

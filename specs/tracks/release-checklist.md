# Track: release checklist

## Goal

Release 0.5.2 to crates.io, GitHub and Pages. CI publishes; the operator runs the steps.

## State

- Waits for units 7 to 9 of [release-0-5-2](release-0-5-2.md); then step 1.

## Decisions

- New crates this time (`specdev-api`, `specdev-herdr`, `specdev-server`): `CRATES_IO_TOKEN` needs the publish-new scope. The operator set it up (2026-11-23), so the token step was removed.

## Units

### 1. Commit

- [ ] commit on `dev` (the hooks run the checks), then `git push origin dev`

### 2. PR

- [ ] `gh pr create --base main --head dev --title "release 0.5.2"`, then `gh pr checks --watch` is green

### 3. Merge

- [ ] merge, which runs Release and Pages; `gh run watch` the Release run

### 4. Verify

- [ ] `cargo search specdev` shows 0.5.2, `gh release view v0.5.2` works, and the site loads

### 5. Install

- [ ] `cargo install specdev specdev-server`, then `specdev skill install --local` and one live `specdev decide`

If the release fails partway, run `gh workflow run publish.yml`: it skips crates that are already published.

## Acceptance

- [ ] specdev check

## Learned

## Checkpoints

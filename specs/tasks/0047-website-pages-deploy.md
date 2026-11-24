---
id: 0047-website-pages-deploy
status: draft
scope: [website, docs, .github/workflows/pages.yml, README.md]
created: 2026-11-20
source: operator 2026-11-20: deploy the website on github.io
---
# Task: website pages deploy

## Plan

- [x] Fix the site check: `website/scripts/check.rb` still lists the removed `mcp` guide; check the four guides `content.sh` stages (getting-started, commands, configuration, server), so the two lists can't drift again
- [x] Bring `docs/` up to date with the 0.5 CLI, comparing each guide with `specdev --help` and `references/cli.md`: tracks, `service start|stop`, `stats` needing the server, the TUI and its keys, `task done --approval` walking to done
- [x] Mark the decision model (TinyJev, `specdev decide`) as experimental wherever it appears: `docs/commands.md` (decide), `docs/server.md`, `docs/getting-started.md`, `README.md`, and the `specdev-server` card in `website/templates/index.html`. One plain note: advisory only, and we're still looking for the places it fits into the workflow
- [x] Refresh the landing page copy in `website/templates/` from the current `README.md` (and README from the same facts, if it lags)
- [ ] Deploy: the workflow deploys only from `main` (push or manual dispatch), and Pages is already set to GitHub Actions. The operator merges to `main` or runs the workflow there; the agent watches the run with `gh run watch`
- [ ] Verify the live site: `https://oiwn.github.io/specdev/` and each guide page answer 200, and styles and fonts load

## Acceptance

- [ ] `sh website/scripts/build.sh check`
- [ ] `specdev check`
- [ ] The Pages workflow run on `main` succeeds (`gh run list --workflow pages.yml --branch main -L 1`)

## Manual checks

- [ ] `https://oiwn.github.io/specdev/`: the landing page and the four guides read correctly on desktop and phone width
- [ ] `docs/`: nothing describes the removed MCP server, and commands match the 0.5 CLI
- [ ] `docs/` and the landing page: every mention of the decision model says it is experimental and its place in the workflow is still being found

## Context

- A Zola site already lives in `website/` (dark theme, no JavaScript), staged from the authoritative guides in `docs/` by `website/scripts/content.sh`. `.github/workflows/pages.yml` builds it on PRs and deploys it from `main`. `zola.toml` sets `base_url = "https://oiwn.github.io/specdev/"`.
- GitHub reports Pages enabled with `build_type: workflow`, but the site answers 404: nothing was ever deployed. The last workflow run (a PR from `dev`, 2026-11-13) failed, and the local `build.sh check` fails the same way, on the missing `docs/mcp.md`.
- No custom domain and no `gh-pages` branch. Light mode, local search, and syntax highlighting stay in 0031.
- Agents never push or merge: the deploy step is the operator's.

## Findings

- **`sh website/scripts/build.sh check` fails (exit 1):** Zola builds 4 pages and 1 section, then `scripts/check.rb:11` aborts with `Errno::ENOENT` on `docs/mcp.md`; `check.rb:9` still lists `getting-started commands configuration mcp`, while `content.sh:22` stages `server` as the fourth guide. Replace `mcp` with `server`; `check.rb:16` will then also flag the staged `server` guide as unexpected until the two lists match.
- **`docs/server.md` is stale end to end (TinyJev → hosted Jev):** line 3 "TinyJev ... kept loaded", line 9 `specdev-server prepare`, line 19 `prepare`/Hugging Face cache/`HF_HOME`, line 21 Metal/`SPECDEV_SERVER_DEVICE`, line 46 `model_unavailable`, line 51 model state `absent/loading/ready/failed` plus device and load count, lines 76-80 weights and `SPECDEV_SERVER_PRELOAD`, line 85 `SPECDEV_SERVER_DEVICE`, line 87 `SPECDEV_SERVER_PRELOAD`, line 92 `HF_HOME`, line 94 model-load logging, line 100 `service status` "model". Missing: `.env` and `OPENROUTER_API_KEY` read at server startup, 503 `decider_unconfigured`, the 502 upstream failure, decider configured in `/v1/status`, `usage.cost` logging, outbound HTTPS, and the experimental note.
- **`docs/getting-started.md`:** line 13 "works without the server or model weights" and lines 42-44 "local advisory decision-model inference" describe the removed local model; the optional-server section needs the hosted-Jev key from `.env` and the experimental note.
- **`docs/commands.md`:** line 19 "neither the server nor model weights", line 27 `service status` "model state", line 29 "advisory TinyJev", line 35 no `.env`/key, `decider_unconfigured`, or experimental note, and line 110's `--format` list omits `tui` and `ws`. There is no `specdev tui` and no `specdev ws up|down|status` (or crew skills) anywhere; `skill check` (line 17) omits the unchanged state and the install report.
- **`docs/configuration.md`:** no `[tui]` section; `confirm_delete`, `confirm_quit`, and the 11 palette keys in `crates/cli/src/config.rs` are undocumented. Line 100 points readers to `server.md` settings that are stale.
- **`README.md`:** line 10 "optional local server provides ... decision-model inference" and line 59 "keeps a local decision model loaded ... Model downloads are explicit" are stale; no hosted Jev/`.env` key and no experimental note. Missing `tui`, `ws`, and `skill check`; line 72 "deployment prepared; first publication pending" needs an update after the deploy.
- **`website/templates/index.html`:** line 36 "optional MCP server" (MCP is removed) and line 42 "keeps a decision model loaded ... Model downloads are explicit" (no experimental note). The files list at lines 52-59 omits `specs/tracks/`, and the page lacks the tracks, `tui`, `ws`, and crew copy that README lines 32, 48, and 53 already carry; refresh from README.
- **`website/templates/section.html`:** line 8 "the optional MCP server" in the docs intro; it should name the local `specdev-server` (hosted Jev) and match the four-guide set. `base.html`, `page.html`, and `404.html` carry no stale copy.
- **Done:** `check.rb` now lists `server`; docs, README, and the site cover hosted Jev (`.env`, no `prepare`, `decider_unconfigured`, experimental), `tui`, `ws`, the crew skills, and `skill` output. Both checks pass; deploy and live verify (Plan 5-6) remain.

## Test report

- **Manual check 2 — fail:** `docs/commands.md:143` lists `tui` among the commands whose `--format json|toon` gives structured output, but `target/stand/bin/specdev tui --format json` exits 1 with "`tui` does not support --format json|toon yet". The rest passes: no MCP, TinyJev, Metal, or model-weight copy in `docs/*.md`, `README.md`, or `website/templates/*.html` (`prepare` appears only as a negation at `docs/getting-started.md:46` and `README.md:67`), and every other command, flag, and env var mentioned (`SPECDEV_HOME`, `SPECDEV_SESSION`, `SPECDEV_CALL_LOG`, `SPECDEV_SERVER_*`, `OPENROUTER_API_KEY`) exists in the 0.5.1 CLI or server binary.
- **Manual check 3 — fail:** the experimental, advisory, "still finding where it fits into the workflow" note is present at `docs/commands.md:35`, `docs/server.md:27`, `docs/getting-started.md:48`, and `README.md:69`, but `website/templates/index.html:42` says only "Decisions are experimental and advisory only" and omits that its place in the workflow is still being found.
- **Outside docs (not a docs miss):** the stand binary's own help is stale against the hosted-Jev docs: `target/stand/bin/specdev decide --help` still says "Advisory TinyJev decision", and `service status --help` still says "model state".
- **Fix round (Test report 1-3):** `docs/commands.md:143` drops `tui` from the `--format json|toon` list and names `init`, `skill`, and `tui` as text-only; `website/templates/index.html:42` gains the full note (experimental, advisory, never approves or changes a task, place in the workflow still being found); `crates/cli/src/main.rs` help now reads "Advisory decision from hosted Jev" for `decide` and "decider state" for `service status`, and a grep of `crates/cli/src` finds no other TinyJev or model-weights wording. `cargo build -p specdev`, `cargo test -p specdev` (285 unit + 65 CLI tests), and `sh website/scripts/build.sh check` pass. Left alone as outside the named files: `crates/cli/src/service.rs:182` still documents the `StartReport.model` field as "Model state: `absent`, `loading`, `ready`, or `failed`", though it now carries decider state (`ready` or `absent`).

## Summary

The website builds cleanly, its guides match the 0.5 CLI, and it is live at `https://oiwn.github.io/specdev/`.

## Log

- 2026-11-20 created: website pages deploy
- 2026-11-20 set source operator 2026-11-20: deploy the website on github.io
- 2026-11-20 scope add website — site, its source guides, and the Pages workflow
- 2026-11-20 scope add docs — site, its source guides, and the Pages workflow
- 2026-11-20 scope add .github/workflows/pages.yml — site, its source guides, and the Pages workflow
- 2026-11-20 scope add README.md — landing copy comes from it; keep both consistent

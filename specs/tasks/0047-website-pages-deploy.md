---
id: 0047-website-pages-deploy
status: draft
scope: [website, docs, .github/workflows/pages.yml, README.md]
created: 2026-11-20
source: operator 2026-11-20: deploy the website on github.io
---
# Task: website pages deploy

## Plan

- [ ] Fix the site check: `website/scripts/check.rb` still lists the removed `mcp` guide; check the four guides `content.sh` stages (getting-started, commands, configuration, server), so the two lists can't drift again
- [ ] Bring `docs/` up to date with the 0.5 CLI, comparing each guide with `specdev --help` and `references/cli.md`: tracks, `service start|stop`, `stats` needing the server, the TUI and its keys, `task done --approval` walking to done
- [ ] Mark the decision model (TinyJev, `specdev decide`) as experimental wherever it appears: `docs/commands.md` (decide), `docs/server.md`, `docs/getting-started.md`, `README.md`, and the `specdev-server` card in `website/templates/index.html`. One plain note: advisory only, and we're still looking for the places it fits into the workflow
- [ ] Refresh the landing page copy in `website/templates/` from the current `README.md` (and README from the same facts, if it lags)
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

## Summary

The website builds cleanly, its guides match the 0.5 CLI, and it is live at `https://oiwn.github.io/specdev/`.

## Log

- 2026-11-20 created: website pages deploy
- 2026-11-20 set source operator 2026-11-20: deploy the website on github.io
- 2026-11-20 scope add website — site, its source guides, and the Pages workflow
- 2026-11-20 scope add docs — site, its source guides, and the Pages workflow
- 2026-11-20 scope add .github/workflows/pages.yml — site, its source guides, and the Pages workflow
- 2026-11-20 scope add README.md — landing copy comes from it; keep both consistent

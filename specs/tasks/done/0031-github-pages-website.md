---
id: 0031-github-pages-website
status: done
scope: [website, docs, .github/workflows/pages.yml, README.md, .gitignore, justfile]
created: 2026-11-06
source: User 2026-11-06: record the agreed Zola + Tailwind landing page and documentation plan as a draft for later
---
# Task: github pages website

## Plan

- [x] Build one custom dark Zola theme for the landing page and documentation: readable type, sparing accents, responsive layouts, keyboard navigation, visible focus, and reduced-motion support; no JavaScript.
- [x] Write a concise landing page with a real task-list preview, CLI/skill/optional MCP explanation, spec files, pipeline, install commands, and docs/GitHub links. Add docs navigation, sidebar, and table of contents for the four guides.
- [x] Keep `docs/` authoritative; place site templates, styling, scripts, and tool configuration under `website/`. Stage guides deterministically into ignored Zola content with metadata and converted documentation links; repository-only skills/references link to GitHub. Builds must not edit source guides or retain deleted pages.
- [x] Build with Zola alone: its built-in Sass compiles `website/sass/site.scss`; no Tailwind, npm, or Node; pin Zola. Provide `just site-dev`, `just site-build`, and `just site-check`, keeping website dependencies separate from Rust builds. Ignore generated content, CSS, and output.
- [x] Add an isolated Pages workflow: validate relevant pull requests; build/publish artifacts for relevant changes to `main` or manual dispatch. Handle the `/specdev/` base path throughout. Keep README concise and add the website link; document local setup and operator steps for enabling Pages and first deployment.
- [x] Verify build, source-change and deletion propagation, internal links/fragments/assets, and desktop/mobile layouts. Present landing/docs navigation for operator review before acceptance.

## Acceptance

- [x] `just site-build`
- [x] `just site-check`
- [x] `typos`
- [x] `git diff --check`
- [x] `specdev check`

## Manual checks

- [x] Operator reviews the landing page and docs navigation on desktop/mobile (dark theme only). — user: "looks good enough"

## Context

User chose a polished landing page plus documentation, Zola + Tailwind, and `docs/` as the authoritative guide source. Target: `https://oiwn.github.io/specdev/`. Implementation started with the user's 2026-11-08 request for a basic cyberpunk sketch: green, magenta, neon, scanlines, and minimal JavaScript. User clarified no `node_modules` and no Node/npm tooling. Output is static HTML/CSS. User 2026-11-08 also refused the standalone Tailwind binary ("why i need binary? i do not want"), so Tailwind was dropped: the stylesheet is plain CSS compiled by Zola's built-in Sass. User 2026-11-08 rejected the first sketch (too much padding, text too small, dull colors), then rejected the cartoonish "synthwave candy" redesign as "overdose of cyberpunk, too childish". Chosen style: dark, restrained neon — graphite `#0d0f14`/`#141821`, border `#262c38`, pink `#ff4fd8` sparingly (primary button, active state), cyan `#3de0f5` for links, 1px borders, no outlines/offset shadows/scanlines. Hero title is "Spec-Driven Development"; page copy must come from `README.md`/`specs/overview.md`, not marketing slogans; the terminal example copies real CLI output. Fonts via a Google Fonts link (Inter, JetBrains Mono), user's choice; that is the only runtime CDN. This task is independent of binary release task 0025; publication remains operator-owned.

User 2026-11-09 accepted the site dark-only and dropped light mode, local search, and richer syntax highlighting. English only initially. No custom domain, blog, analytics, backend, or versioned documentation. Use one custom theme rather than a separate mdBook site. Prepare deployment automation here; enabling Pages and the first public deployment remain explicit operator steps.

`site-check` must cover production-base-path links, fragments, assets, and staged-content consistency. Run the documented dependency installation and build from a clean checkout; record exact underlying commands and results during verification. Public content must describe implemented capabilities only, with decision results advisory and MCP optional.

Implementation references: [Zola templates](https://www.getzola.org/documentation/templates/), and [Zola Pages deployment](https://www.getzola.org/documentation/deployment/github-pages/).

## Summary

Add a polished Zola landing page and documentation site with reproducible builds and GitHub Pages deployment automation.

## Findings

Body 17px, nothing under 13px. Front page: hero + terminal (output captured from the source-built CLI in a scratch repo), CLI/skill/MCP cards, spec files, pipeline, install. Docs index, four guides, plain 404; `content.sh` guide descriptions are plain statements. Zero browser scripts; CSS about 11 KB. The installed binary predates the aligned `task list` output in source; reinstall belongs to 0032. Headless Chromium screenshots at 1440px and 390px looked right. Zola 0.23.6 is the only pinned build tool; Ruby standard library checks links and source consistency.

`just site-check` passed for seven HTML pages, fragments, assets, production base path, guide consistency, and stale-stage removal. The Pages workflow is prepared and its pinned Zola artifact exists; no GitHub run or public deployment was performed.

## Review

- Diff stays in scope: `website/`, `docs/getting-started.md`, `.github/workflows/pages.yml`, `README.md`, `.gitignore`, `justfile`.
- Build needs only Zola (Sass built in); no Node, npm, Tailwind, or browser scripts. Fonts are the one external request, by the user's choice.
- Page copy matches README/overview and describes implemented features only; MCP is marked optional and advisory. Terminal example is real CLI output.
- Open after close: enabling Pages and the first deployment (operator steps in `website/README.md`).

## Log

- 2026-11-06 created: github pages website
- 2026-11-06 set source User 2026-11-06: record the agreed Zola + Tailwind landing page and documentation plan as a draft for later
- 2026-11-06 scope add website — Zola and Tailwind site, authoritative guides, Pages deployment, navigation link, generated-file exclusions, and local recipes
- 2026-11-06 scope add docs — Zola and Tailwind site, authoritative guides, Pages deployment, navigation link, generated-file exclusions, and local recipes
- 2026-11-06 scope add .github/workflows/pages.yml — Zola and Tailwind site, authoritative guides, Pages deployment, navigation link, generated-file exclusions, and local recipes
- 2026-11-06 scope add README.md — Zola and Tailwind site, authoritative guides, Pages deployment, navigation link, generated-file exclusions, and local recipes
- 2026-11-06 scope add .gitignore — Zola and Tailwind site, authoritative guides, Pages deployment, navigation link, generated-file exclusions, and local recipes
- 2026-11-06 scope add justfile — Zola and Tailwind site, authoritative guides, Pages deployment, navigation link, generated-file exclusions, and local recipes
- 2026-11-08 draft approved: Let's do it, basic sketch, frontpage + docs
- 2026-11-08 advance draft → ready
- 2026-11-08 scope approved: website, docs, .github/workflows/pages.yml, README.md, .gitignore, justfile
- 2026-11-08 advance ready → in-progress/implement
- 2026-11-09 advance in-progress/implement → in-progress/verify
- 2026-11-09 advance in-progress/verify → in-progress/review
- 2026-11-09 advance in-progress/review → approval
- 2026-11-09 approved: now we're talking! looks good!
- 2026-11-09 advance approval → done

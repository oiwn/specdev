# Website

Static Zola site with a custom dark theme (graphite with sparing pink/cyan accents). No Node, npm, or browser JavaScript. Fonts (Inter, JetBrains Mono) load from Google Fonts; system fallbacks keep the site readable without them. `docs/` at the repository root remains the authoritative guide source; `scripts/content.sh` rebuilds generated Zola pages from those files.

## Tools

- Zola 0.23.6 — the only build tool. Its built-in Sass compiles `sass/site.scss` (plain CSS) into `site.css`.
- Ruby (standard library only) for generated-site link checks; not needed to serve the site.

## Local workflow

From the repository root:

```sh
just site-build
just site-check
just site-dev
```

Open the URL printed by Zola. Templates and styles reload automatically. After editing source guides in `docs/`, restart `just site-dev` to restage them. Production output goes into `website/public/`, which is ignored. Generated files are not committed.

## GitHub Pages

The separate Pages workflow validates pull requests and deploys relevant changes on `main` or manual dispatch. In this repository's Settings → Pages, choose GitHub Actions as the source. The configured production address is `https://oiwn.github.io/specdev/`; there is no custom domain or `gh-pages` branch.

The theme is dark only: graphite panels, 1px borders, pink for the primary action and active state, cyan for links, and native HTML navigation. Page copy comes from `README.md` and `specs/overview.md`; the terminal example copies real `specdev task list` / `task show` output. Light mode, local search, and richer syntax highlighting remain open in task 0031.

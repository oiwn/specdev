# Website: pages, content, demos

Design for the Zola site in `website/` (draft 2026-12-14; work in the stored task `website-ai-fancy`). The site shows what specdev is today: specs in the repo, tasks in the store, the TUI for review, a crew of agents in herdr. The TUI pictures are generated from the real TUI, so they never drift. The look keeps specdev's identity (graphite panels, 1px borders, pink for the primary action, cyan for links) with a calm animated backdrop.

## Decisions

- Pages: Home, Workflow, TUI, Crew, plus the docs staged from `docs/` (operator, 2026-12-14).
- The TUI demos come from the real TUI: a test-only exporter draws key scripts on ratatui's test backend and writes frame files (operator, 2026-12-14).
- Demos are scripted stories that loop; they pause on hover or focus and stay still under reduced motion (operator, 2026-12-14).
- Small vanilla JavaScript is allowed: no npm, no bundler, no dependencies (operator, 2026-12-13).
- The reference site the operator pointed at lends technique only (layers, knobs, reduced motion); it is never named here or in the repo, and none of its cypherpunk details (glitch headline, scanlines, hazard stripes, stencil numbers) come along.
- Fixtures on the site are neutral: project `alpha`, tasks like `add-search-filters`, `retry-uploads`, `rate-limit-login`; nothing from the operator's own projects.

## Pages

### Home `/`

- **Hero:** eyebrow `specdev · CLI · TUI · agent skills`; headline along the lines of "Specs your agents follow. Tasks you approve."; lead: Markdown specs in your repo, a task store with a pipeline, a terminal view for review, and a crew of agents in herdr. Buttons: Get started, See the TUI. Right side: a short TUI demo loop; the polygon figure floats in the backdrop.
- **Related research:** the SDAD paper note, its own section right under the hero and above Features (moved up by the operator, 2026-12-16).
- **The loop:** five steps, each linking to Workflow: write specs; the agent drafts a task; you review and approve it in the TUI; agents implement, verify and review; you accept, and the summary lands in `CHANGELOG.md`.
- **The roguelike pitch (operator, 2026-12-16):** a section titled "Drive your agents forward like playing a roguelike RPG", three sentences: every task is a quest with a written plan and acceptance checks; the agents are the party, each on a quest and reporting back; the gates are the checkpoints where you approve the plan and accept the result. It sits after the loop and links to Workflow.
- **The parts:** cards for the CLI, the TUI, the agent skills (specdev, orchestrator, crew, workspace, decide, code-health), specdev-server (task store, mail, code stats; `decide` marked experimental), and the herdr workspace (optional).
- **TUI teaser:** one wide frame, linking to `/tui/`.
- **Crew teaser:** a `.ws.ron` snippet beside a small picture of the layout it builds, linking to `/crew/`.
- **Principles:** a tool for agents, not an orchestrator; runs no project commands; prose stays yours, commands own the structure; macOS and Linux.
- **Install:** `cargo install specdev specdev-server`, `specdev init`, `specdev skill install --local`, start the service. Homebrew and Nix lines join when `install-channels` ships.

### Workflow `/workflow/`

- The spec files: `ctx.md`, `overview.md`, tracks, `ideas.md`, `roadmap.md`, and what goes where.
- Stored tasks and the pipeline: draft → ready → implement, verify, review → approval → done; the fix loop, blocked, drop. The gates: the operator's approval, `## Review` before approval, `## Summary` into the changelog.
- Tracks next to tasks: when each fits.
- Remarks: `^^^` from the operator, `&&&` from the agent, threads.
- `specdev check` and `fmt`; `decide`, experimental and advisory.
- Short real CLI output with the neutral fixtures (`task show`, `task log` in the readable timeline wording). The docs stay the reference; each section links to its guide.

### TUI `/tui/`

- A large demo playing the review-a-draft story.
- Sections, taken from `specs/stories.md`: the layout (files pane, view, status bar) as an annotated frame, with a note that each task row opens with one icon for its state; remarks and threads; ticking manual checks; the timeline; approve and delete with their confirm boxes; the command palette and themes (a demo cycling themes); a key reference, `L` for the legend of task icons among the keys, and the `[tui]` settings.

### Crew `/crew/`

- herdr in one line, with a link to it.
- A sample `.ws.ron` with neutral names and the layout it builds: tabs `spec`, `crew`, `code`; the crew tab holds orch, worker-1 and worker-2.
- The crew demo: orch splits a unit into packages, prompts the workers (`herdr agent prompt`), their status dots go working then idle, reports arrive through `specdev msg`, orch reviews and runs the checks, the task advances.
- The skills behind each role (orchestrator, crew, workspace), and the rule: specdev builds the workspace, it doesn't drive the agents.

### Docs `/docs/…`

- Staged from `docs/` by `website/scripts/content.sh` as today; only the styling changes here. Refreshing the guides' content is release unit 3 (`specs/tracks/release.md`).

## Look

- Sass split into partials, imported in order by `site.scss`: palette (every colour and motion knob), helpers, effects, figure, details, pages.
- A fixed backdrop of `aria-hidden` layers behind the content: a faint dot or grid field, a committed texture, film grain.
- The figure, `static/js/figure.js`: a flat polygon drifting slowly in 3D (small tilt, rotation, drift) whose vertices each wander toward slowly moving targets, so the shape keeps changing. Thin edges, small vertex dots, pink and cyan on graphite. Vertex count, speed and size come from `zola.toml` `[extra]`. It stops while the tab is hidden; without JavaScript or under reduced motion it is a still shape.
- Details in specdev's own voice: calm, "spec and structure" rather than "hacker terminal" (for example section numbers set like spec headings, a soft glow on the primary action, fade-in on scroll). Every animation sits under `prefers-reduced-motion: no-preference`.

## Demos

- **Frame format** (JSON, both demos): `{ "width", "height", "frames": [ { "rows": [ [ [text, style], … ], … ], "hold_ms", "caption" } ] }`. A row is a list of runs; `style` is a class name or `{fg, bg, bold}`. Named TUI colours map to palette variables; RGB colours become inline hex.
- **Player,** `static/js/demo.js` (about 8 KB, no dependencies): renders frames as spans in a `<pre>`, steps through them with their hold times and captions, has play/pause and step buttons, pauses on hover or focus. Under reduced motion it shows still frames the reader steps through.
- **Without JavaScript:** a Zola partial holds the first frame as static HTML; the player replaces it.
- **TUI frames:** the exporter `src/tui/site_frames.rs` is `#[cfg(test)]`, one `#[ignore]` test `export_site_frames`, run by `just site-frames`. It reuses the TUI test harness (a model over a cache of stored tasks, key presses, test-backend draws) and plays three stories:
  - review a draft: move to the task, step into the Plan, `c` and a remark, the agent's `&&&` answer appears, `A`, `y`, the header turns approved;
  - tick and timeline: tick a manual check, read the timeline lines;
  - palette and themes: Ctrl+P, Switch theme, step through themes.
- It writes `website/static/demos/tui-<story>.json` and `website/templates/partials/tui-<story>.html` (output folder from `SPECDEV_SITE_OUT`). The files are committed, since the site build runs no cargo; re-running the recipe must give identical files.
- **Crew demo:** a hand-written event script, `static/demos/crew.json`. Each event names a pane and appends a line, changes a status dot, or adds a mailbox line. The player draws three pane boxes under a herdr-like tab bar with a mailbox strip; the `spec` tab shows a TUI frame.

## Checks

- `website/scripts/check.rb` allows `<script>` only from `/specdev/js/` and checks that every demo file a page references exists and parses.
- `website/README.md` drops "no browser JavaScript" and documents the partials, the knobs and the demos.
- `.github/workflows/pages.yml`: Zola through `taiki-e/install-action`, current Pages action versions; pull requests still build and check.

## Open

- Whether the home hero shows the TUI demo or a still frame on phone width.

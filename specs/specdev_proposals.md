# specdev friction log

## Proposal: crew model (for upstream)

**Problem.** The crew model in specdev 0.5.2 is generic and fixed:
- the `crew` and `orchestrator` skills name three roles (coder, tester, researcher);
- workers report only into task files;
- the skills are overwritten on reinstall;
- `.ws.ron` knows agents only as layout leaves.

Real projects differ in roster, models and layout. In side project (one week of daily crew use) the model broke down in these ways, each logged below with evidence:
- **The orchestrator stopped delegating.** It couldn't tell whether a worker could see images, so it did a visual review itself.
- **Reports for track work** had nowhere to go, so they lived in pane scrollback.
- **opencode workers fall back to Plan mode** on every `/new`, and the orchestrator resets them by hand.
- **A worker restarted a long, shared run on its own** and broke another agent's session.
- **Local notes in the managed skills were lost on reinstall.**
- **`.ws.ron` silently ignored an unknown field**, and adding a tab required tearing down the live crew.
- theorb also runs a **subject agent:** a sandboxed agent under test, driven by the orchestrator, that is not crew. The model has no place for it.

**Variants for specdev's scope:**
- **A. Protocol only.** specdev owns the orchestrator↔worker protocol, and roles are project prose. Light, but every project rewrites the same roster and nothing can be checked.
- **B. Protocol + declared roster (recommended).**
  - specdev owns the doctrine, the protocol and the per-agent-kind adapters.
  - The project declares its roster in config, and specdev validates it and hands it to the skills.
  - Project behavior lives in project skills that reinstall never touches.
- **C. Full crew framework** (role packs, scheduling, locks). Too much, and it couples specdev to herdr and agent internals.

**B in detail:**
1. **Doctrine (managed `orchestrator` skill).** One orchestrator per workspace is the hub: it talks to the operator and owns specs, task state and commits. Workers do hands-on work. Subjects are agents under test: they never get crew skills or repo access. The skill lists the orchestrator's powers explicitly, each with its herdr command:
   - start/stop an agent;
   - prompt it;
   - wait (timeouts in ms);
   - read the screen;
   - send keys / answer dialogs;
   - reset context;
   - kill and restart a stuck agent;
   - open a scratch workspace.
2. **Roster (project-owned, validated).** `Agent` in `.ws.ron` gains optional fields, and `specdev ws status` prints them as a roster table. Layout stays free (any tabs and splits); the roster is simply the agents in the file. The same shape fits theorb's 1+2 crew tab plus a subject on another tab, and a 2-agent setup.
   - `role: orchestrator | worker | subject`;
   - `does: [...]` (project-defined, e.g. code, test, research, review);
   - `can: [vision, browse, shell, paid-api]`;
   - `model` (informational);
   - `skills: [...]` (project skills that role must load).
3. **Reports.**
   - **Task work** reports in the task file, as now.
   - **Track work** reports in a `## Reports` section of the track file: one short block per agent, which the orchestrator trims at checkpoints. Alternatively, a `specdev report <agent>` command (stdin) writes it.
4. **Agent-kind adapters.** A per-kind reset recipe, exposed as `specdev ws reset <agent>`:
   - opencode: `/new` puts it in Plan mode, then `shift+tab`, verified from the footer `┃ (Plan|Build) · `; a plain `Plan` grep also matches model labels such as "Coding Plan";
   - claude: `/clear`.
5. **Shared-state rule (managed `crew` skill).** Workers never start or restart long, paid or shared-state runs unless the prompt says so; on a failure they report and stop.
6. **Project overlays.** The skills read `.agents/skills/<name>/LOCAL.md` (or `specs/crew.md`) after the managed text, and reinstall keeps it.
7. **Workspace ops.**
   - `specdev ws apply` adds missing tabs/panes without restarting live agents.
   - Unknown `.ws.ron` fields are errors, as the `workspace` skill already says.

**What stays the project's:** its roster and models, role skills, layout, and the sandboxes of its subject agents.

**Open questions for the specdev team:**
- Does the roster belong in `.ws.ron` (next to the layout) or in `specdev.toml` (next to the task contract)?
- Should herdr own the per-kind adapters, with specdev only calling them?
- Should reports be a command or a convention?

## Log

- **2026-11-13 — no way to close a task as WONTDO.** Closing superseded drafts `0055` and `0060`. `specdev task done 0055 --approval "WONTDO" --dry-run` → `error: 0055-mcp-local-smoke is draft; only tasks in approval can be done`. A draft can't reach approval without `task approve`, which records approval of work that will never happen. Workaround inside the rules: `specdev task block <id> --reason "WONTDO — …"`; the user decides. Suggestion: `specdev task drop <id> --reason "..."` (any open status → done/ with a WONTDO log line and no CHANGELOG entry). **Resolved 2026-11-13:** `specdev task drop` exists; `0055` dropped with it.
- **2026-11-14 — `grade huge` doesn't lift the scope limit.** Rewriting the `0074` draft: `specdev task set 0074 grade huge` succeeded, yet `specdev check` still reports `warning[quality-scope]: 17 scope entries (max 12 for task files); … or raise the grade`. Same on `0073` (27 entries, grade huge). The project's `specdev.toml` defines no `[quality.grade.*]` tables, so the built-in `huge` seems to leave the scope cap at 12. Suggestion: make the built-in `huge` raise or drop `max_scope`, or have the warning say which grade would cover it.
- **2026-11-23 — crew workers have no declared capabilities.** Reviewing generated-site screenshots, the orchestrator did the work itself instead of delegating: nothing in `.ws.ron` or the crew skill says whether a worker's model can see images, browse, or what it costs, so delegating meant guessing (the tester runs GLM-5.3-Flash; vision unknown). Suggestion: an optional `capabilities: [vision, browse, ...]` per agent in `.ws.ron`, surfaced by `specdev ws status` and named in the orchestrator skill's routing rules.
- **2026-11-23 — no report slot for track work.** The crew skill tells workers to report in the task file (`## Test report`), but under a track there is no task file. Reports landed only in pane scrollback, which the orchestrator scrapes with `herdr agent read`. Suggestion: a track-level report target (e.g. `specs/tracks/<slug>/reports/<agent>.md` or a `## Reports` section the worker may append to), or `specdev report <agent> <text>`.
- **2026-11-23 — opencode workers fall back to Plan mode.** Every `/new` (the skill's "fresh context") puts an opencode pane in Plan mode, where it can't edit; the orchestrator must send `shift+tab` and verify by grepping the footer — and the obvious grep for "Plan" matches the model label "Coding Plan". Suggestion: the orchestrator skill documents the reset recipe per agent kind, or `.ws.ron` `Agent` takes a start mode / `specdev ws reset <agent>` does it.
- **2026-11-23 — `.ws.ron` `Agent` silently ignores unknown fields.** A `command:` field on an `Agent` leaf parses as unknown and is dropped without a warning (specdev 0.5.2), contradicting the `workspace` skill's "unknown fields are errors"; the stand pane needed a `Cmd(...)` workaround. Suggestion: reject unknown fields in `specdev ws status`/`check`, or support a launch-command override.
- **2026-11-23 — managed skills overwrite local notes.** `crew`/`orchestrator` are reinstalled from specdev and local edits (e.g. the opencode mode-switch note) are lost; they had to move to agent memory. Suggestion: a project overlay (`.agents/skills/<name>/LOCAL.md` read after the managed file) that reinstall keeps.
- **2026-11-23 — workers run long or shared jobs unasked.** A worker restarted a 20-min run on its own after its shell killed the first one, and the second run broke another agent's session (project detail in `specs/agent-workflow.md`). The crew skill has no rule for shared resources (stands, paid APIs, long runs). Suggestion: a crew rule "never start or restart long, paid or shared-state runs unless the prompt says so; report and stop instead".
- **2026-11-23 — new `.ws.ron` tabs need a full `ws down && ws up`.** Adding the `stand` tab showed `tab stand: missing` in the live workspace; the only way in is tearing down every pane (and agent context). Suggestion: `specdev ws apply` that adds missing tabs/panes without touching running ones.

# herdr — runtime and workspace for the swarm

Design draft from the operator session 2026-11-21. herdr is the terminal multiplexer that hosts the agents of `specs/swarm.md` and the operator's working tabs. specdev manages it: it builds the session from `.ws.ron` and starts, prompts, stops, and restarts agents. Nothing here is built yet.

## Decisions

- herdr replaces rmux, for the specdev repo first.
- **specdev manages herdr** (operator 2026-11-21). The CLI talks to herdr's Unix socket directly; specdev-server is not involved, since herdr needs no credentials.
- `.ws.ron` stays the per-project session file and becomes the rule for running herdr. The operator's dotfiles CLI that read it for rmux is retired.
- **No shell scripts**, not even for phase 0. Everything is Rust over herdr's socket API.
- The herdr client is a workspace crate (`crates/herdr`), behind a `herdr` cargo feature of the CLI, on by default. It is the herdr implementation of the `Runtime` backend in `specs/swarm.md`.
- Rejected: a herdr plugin with a `[[startup]]` command (it runs on every server restore, after herdr has already restored the layout); a separate bootstrap binary (one binary is simpler while every project of the operator uses specdev).

Principles that change when this is built: `AGENTS.md` (Design principles: "never launches agents", "Agent-agnostic") and `specs/factory.md` (Direction). The herdr feature is the one place where specdev assumes a specific harness; the core stays agent-agnostic.

## What herdr provides

Researched 2026-11-21 against the herdr TUI docs (`herdr.dev/tui/docs/`, skill v0.9.5); the points marked **measured** were checked hands-on the same day on a scratch session (herdr 0.9.5, protocol 22). Full results: "Hands-on results" below.

- A server owns all terminals; clients attach and detach, agents keep running. Named sessions have their own socket: `~/.config/herdr/sessions/<name>/herdr.sock`, selected with `--session <name>` or `HERDR_SESSION`.
- A CLI and a socket API (newline-delimited JSON over a Unix socket) cover workspaces, tabs, panes, agents, layouts, events, and worktrees. `herdr api schema --json` prints the schema.
- Panes managed by herdr get `HERDR_ENV=1`, `HERDR_SOCKET_PATH`, `HERDR_WORKSPACE_ID`, `HERDR_TAB_ID`, `HERDR_PANE_ID`, so an agent can target its own pane with `--current`.
- Agent states: `idle`, `working`, `blocked`, `done`, `unknown`. opencode and Pi integrations report state directly (`herdr integration install opencode`); others are read from the screen.
- Session restore after a server restart brings back workspaces, tabs, panes, cwd, layout, and focus, and resumes agents that reported a native session reference (`[session] resume_agents_on_restore`). Other panes come back as shells. **Measured:** ids and labels survive; without integrations every pane, agents and argv commands included, comes back as a plain shell.
- No declarative session file exists (nothing like tmuxp). The closest pieces: plugins with `[[startup]]` commands that run after the session is restored, and `layout.apply`. **Measured:** `layout.apply` builds a whole tab in one call (splits, ratios, labels, cwd, env) and does start each pane's argv `command`.
- Config: `~/.config/herdr/config.toml` (`herdr --default-config` prints the defaults, `herdr server reload-config` applies changes).

CLI equivalents of the calls specdev makes (useful for manual checks):

```sh
herdr tab create --label research --no-focus            # → .result.root_pane.pane_id
herdr pane split --current --direction right --ratio 0.5 --no-focus  # → .result.pane.pane_id
herdr agent start coder --kind opencode --pane <id> -- <agent args>
herdr agent prompt coder "Run task 0048" --wait --until done --until blocked --timeout 1800000
herdr agent wait coder --until done --until blocked --timeout 1800000
herdr agent read coder --source recent-unwrapped --lines 80
herdr agent send-keys coder ctrl+c                       # stop; the pane returns to a shell
herdr pane close <pane_id>
herdr notification show "coder blocked" --body "task 0048"
```

## Gotchas

- `blocked` means an approval or question dialog is open. `agent prompt` then sends nothing and returns `agent_blocked`. Workers need permission configs that allow normal repo work, or the orchestrator burns tokens on dialogs and pings the operator.
- On macOS oversized input lines can be rejected, and success means queue admission, not execution. Prompts are short pointers; the agent reads the task file.
- A timeout or `agent_prompt_stalled` does not prove the prompt was not delivered. Read the pane before resending.
- Full-screen agents (opencode, Claude Code) cannot be read with `--lines` while working (`agent_not_idle`). Results travel as mailbox reports, not screen reads.
- Wait calls have no default timeout; always pass one.
- `layout.apply` takes `workspace_id` (append a tab) **or** `tab_id` (replace it), never both: herdr answers `invalid_target` (measured 2026-11-22).
- **The socket's `agent.start` returns while the launch is pending** (`launch_pending: true`, status `unknown`); only the `herdr agent start` CLI waits for readiness. Follow it with `agent.wait` until idle, blocked, or done (measured 2026-11-22). `ws up` launches all agents first, then waits for each.
- A Claude Code agent in a folder it hasn't seen opens its "trust this folder" dialog and shows as `blocked` (measured). `ws up` reports it; answer it once in the pane.
- `agent start` needs a pane at an idle shell prompt (else `agent_pane_busy`). There is no `agent stop`: send `ctrl+c` or the agent's exit, then start again in the same pane. Names must match `[a-z][a-z0-9_-]{0,31}` and are freed when the agent exits (**measured:** at once; a live name gives `agent_name_taken`).
- **A pane's argv `command` replaces its shell.** When the command exits the pane closes, and a tab left without panes disappears (measured with `echo`). Short commands such as `eza --long` must be typed into a shell pane instead.
- `layout.apply` with a `tab_id` replaces that tab: the old tab and its processes go, a new tab id comes back. Without `tab_id` it appends a new tab to the workspace.
- `workspace.create` also creates a first tab (label `1`) with one shell pane.
- `herdr --session <name> server` runs in the foreground (`detached_server_daemon: false` in `ping`); a caller that starts it must detach it.
- herdr.dev now leads with a desktop app (herdr-app, `hc` CLI); the TUI has its own server and docs under `/tui/docs/`. Pin a herdr version and keep it behind the `Runtime` interface.

## Client crate

- Official surfaces: the `herdr` CLI (JSON on stdout, JSON errors on stderr, exit 1 for server errors and 2 for syntax errors) and the raw socket API. No official SDK.
- Community: a TypeScript SDK (Dillon Mulroy's herdr-ts-sdk, with an Effect fork on JSR) for Node. It pins one wire protocol version and refuses servers on another, so the protocol is versioned.
- No Rust crate found. `crates/herdr` is our own: `std::os::unix::net::UnixStream` plus serde, typed requests and responses for the methods we use (ping, workspace, tab, pane, layout, agent, snapshot), and a protocol-version check at connect, like the TypeScript SDK. **Decision:** hand-written types for those methods only; the schema is 272 KB and ~110 methods, so no code generation. A schema test fixture can catch drift later.
- **Wire format (measured):** one JSON object per line, `{"id","method","params"}` → `{"id","result":{"type":…}}` or `{"id","error":{"code","message"}}`. **One request per connection:** the server answers the first line and closes; a second line on the same stream gets no reply.
- **Version check (measured):** `ping` returns `{"type":"pong","version":"0.9.5","protocol":22,"capabilities":{…}}`; the schema carries the same `protocol`. Pin protocol 22 and refuse others with a clear error.
- Socket resolution follows herdr's order: an explicit session name, `HERDR_SOCKET_PATH`, `HERDR_SESSION`, then the default socket. Default: `~/.config/herdr/herdr.sock`; named: `~/.config/herdr/sessions/<name>/herdr.sock` (measured; the `HERDR_SOCKET_PATH` precedence was not checked).
- **A stopped session is an error, not a start (measured):** API calls return `server_not_running`. The client reports it; starting the server is the caller's decision (`ws up`).
- Errors map to the CLI's `Error` enum; herdr error codes stay distinguishable so callers can act on them. **Measured codes are specific:** `server_not_running`, `invalid_request`, `tab_not_found` (per object, not a generic `not_found`), `agent_name_taken`, `agent_pane_busy`, `timeout`. From the docs, not yet seen: `agent_blocked`, `agent_not_ready`, `agent_prompt_stalled`, `agent_not_idle`. Keep the code as a string next to a few typed variants, so new codes don't break parsing.

## Session file — .ws.ron

Draft format, extending today's `.ws.ron`. Tabs keep today's order; the second tab (a single opencode today) becomes the crew: the orchestrator on the left half, the right half split top and bottom into coder and tester.

```ron
(
    session: "specdev",
    workspace: (label: "specdev", cwd: "."),
    environment: { "RUST_LOG": "info", "SPECDEV_ENV": "dev", "EDITOR": "hx" },
    tabs: [
        (label: "spec", layout: Cmd("specdev tui")),
        (label: "crew", focus: true, layout: Split(Right, 0.5,
            Agent(name: "orch", kind: "claude", args: []),
            Split(Down, 0.5,
                Agent(name: "coder", kind: "opencode", args: ["-m", "glm-5.3-flash"], env: { "SPECDEV_SESSION": "coder" }),
                Agent(name: "tester", kind: "opencode", args: ["-m", "glm-5.3-flash"], env: { "SPECDEV_SESSION": "tester" }),
            ),
        )),
        (label: "code", layout: Cmd("hx")),
        (label: "cmd", layout: Cmd("eza --long")),
        (label: "files", layout: Cmd("yazi")),
    ],
)
```

- Layout nodes: `Split(direction, ratio, first, second)` with `Right` or `Down`; leaves `Cmd(command)`, `Agent(name, kind, args, env)`, or `Shell`. The tree maps one to one onto herdr's `LayoutNode` (`split` / `pane`).
- **Every leaf is a shell pane.** A `Cmd` is typed into the shell (`pane.send_input` with `enter`), never passed as herdr's argv `command`, so the pane survives the command's exit and comes back usable after a restore.
- **Pane labels identify leaves.** An `Agent` pane's label is its name; any other leaf is `<tab>` in a one-pane tab, else `<tab>.<n>` in tree order. `up` finds panes by these labels, not by herdr ids.
- `environment` applies to every pane; a leaf's `env` adds to it. herdr's own `HERDR_*` variables always win (measured: a pane's `env` and `HERDR_PANE_ID` both reach the shell).
- The researcher is not in the file: it is started on demand with `specdev agent start researcher` in a new tab.

## Commands

```text
specdev ws up       # build the session from .ws.ron; idempotent
specdev ws down     # stop agents by name, close the workspace
specdev ws status   # workspace, tabs, panes, agents with their states

specdev agent status                       # herdr state + current task per agent
specdev agent start researcher             # new tab, start an agent not in .ws.ron
specdev agent assign coder 0048            # prompt with the role template and the task id
specdev agent wait coder --timeout 30m     # until done or blocked
specdev agent restart tester --prompt stand:smoke
specdev agent stop researcher              # ctrl+c, wait for the shell, close if not in .ws.ron
```

Every command supports `--format text|json|toon` like the rest of the CLI.

### ws up

1. Connect to the named session's socket. On `server_not_running`, spawn `herdr --session <name> server` detached (own process group, null stdio) and wait for `ping`.
2. Find the workspace by label; create it with its `cwd` and without focus if missing. Its default tab `1` is replaced by the first `.ws.ron` tab.
3. For each tab: one `layout.apply` with the whole tree (labels, ratios, cwd, merged env, no `command`), passing `tab_id` only to replace the default tab.
4. Type each `Cmd` into its pane (found by label), then `agent.start` each `Agent`. Agents start last.
5. Focus the tab marked `focus`, then attach the terminal to the session (or print `herdr session attach <name>` when not on a terminal).

**First version builds only from scratch** (operator 2026-11-22). If the workspace already exists, `up` builds nothing: it attaches when the crew agents are live, else it suggests `ws down` then `ws up`. `ws down` is one `workspace.close`, which kills every process in it (measured). Restoring a session (herdr brings back the layout after a restart, but every pane as a bare shell) is later work; the label and idle-shell checks (`foreground_process_group_id == shell_pid` in `pane.process_info`) are the starting point for it.

### agent commands

- Prompts come from role templates (one per role), filled with the task id. Workers read the task file and the skill themselves. Templates live in the project (location to decide: `specdev.toml` or `specs/roles/`).
- `assign` refuses when the agent is `blocked` or `working` and says why.
- Every worker ends a turn with a structured report through the mailbox (`specs/swarm.md`): `done`, `failed`, or `input-required`, with a few lines of summary.
- The orchestrator runs `specdev agent wait …` as a background command, spending no tokens while it waits, then reads the report.
- Claude Code permissions for the orchestrator: allow `Bash(specdev *)`; the raw `herdr` CLI only for manual debugging.

## Hands-on results

Measured 2026-11-21 on a scratch session (`HERDR_SESSION=scratch`, herdr 0.9.5, protocol 22), removed afterwards. No integration was installed and no agent was prompted.

- **Starting a named session:** CLI and socket calls never start a server; they fail with `server_not_running`. `herdr --session scratch server` starts it headless, in the foreground; the socket answers within a second.
- **Socket methods:** `pane.split {direction: right|down, ratio, target_pane_id, cwd, env, focus}`; `agent.start {name, kind, pane_id, args, timeout_ms}` (timeout 3000–300000 ms). There is no `pane.run`: the CLI's `pane run` equals `pane.send_input {pane_id, text, keys: ["enter"]}` (measured). `ws up` needs no `pane.split` at all, see `layout.apply`.
- **`layout.apply`** builds a tab in one call and starts argv commands; it replaces a tab given by `tab_id`. Commands that exit close their pane (see Gotchas).
- **opencode under herdr, no integration:** `agent start --kind opencode` took 3.7 s and detected `idle` from the screen; `agent read --lines` worked while idle.
- **Claude Code under herdr, no integration:** `agent start --kind claude` detected `idle`, and the screen was readable while idle.
- **Stop:** `ctrl+c` via `agent send-keys` returned opencode's pane to `zsh` within 250 ms; the agent left `agent list` at once.
- **Restart:** after `session stop` and a new headless start, the workspace, tab, pane ids, and labels came back; all three panes (two agents, one `top`) were bare `zsh`, and `agent list` was empty.
- **Protocol:** `ping` → `version` and `protocol`; also in `herdr api schema --json`.
- **`session.snapshot`** returns workspaces, tabs, panes, agents, and layouts in one call: enough for `ws status`.

Still open, each needs the operator:

- **Integrations** (`herdr integration install opencode|claude`) write into the agents' global configs, so they were not installed. Open: state reporting while working, and whether agents resume after a restart with them.
- **Worker permissions:** which opencode permission settings keep a GLM worker out of `blocked`. Needs a real prompt.
- **Attach** after a headless start (`herdr session attach <name>`) from a real terminal.

## Build order

1. **Done (0049):** `crates/herdr` client with ping, version check, workspace, tab, pane, layout, agent, and snapshot calls.
2. **Done (0050, 0051):** `.ws.ron` parser and `specdev ws up|down|status`; the specdev repo moves off rmux.
3. `specdev agent status|start|stop|restart|wait`.
4. Role templates and `specdev agent assign`, plus the `crew` skill (placeholder in `skills/crew/SKILL.md`: role, orchestrator, task, reports), bundled in `crates/cli/src/skill.rs`; the orchestrator drives one coder on one real task (phase 0 in `specs/swarm.md`).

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
- The researcher is not in the file: the orchestrator starts it on demand with herdr (`herdr tab create`, then `herdr agent start researcher …`).

## Commands

```text
specdev ws up       # build the session from .ws.ron; idempotent
specdev ws down     # stop agents by name, close the workspace
specdev ws status   # workspace, tabs, panes, agents with their states
```

Every command supports `--format text|json|toon` like the rest of the CLI.

### ws up

1. Connect to the named session's socket. On `server_not_running`, spawn `herdr --session <name> server` detached (own process group, null stdio) and wait for `ping`.
2. Find the workspace by label; create it with its `cwd` and without focus if missing. Its default tab `1` is replaced by the first `.ws.ron` tab.
3. For each tab: one `layout.apply` with the whole tree (labels, ratios, cwd, merged env, no `command`), passing `tab_id` only to replace the default tab.
4. Type each `Cmd` into its pane (found by label), then `agent.start` each `Agent`. Agents start last.
5. Focus the tab marked `focus`, then attach the terminal to the session (or print `herdr session attach <name>` when not on a terminal).

**First version builds only from scratch** (operator 2026-11-22). If the workspace already exists, `up` builds nothing: it attaches when the crew agents are live, else it suggests `ws down` then `ws up`. `ws down` is one `workspace.close`, which kills every process in it (measured). Restoring a session (herdr brings back the layout after a restart, but every pane as a bare shell) is later work; the label and idle-shell checks (`foreground_process_group_id == shell_pid` in `pane.process_info`) are the starting point for it.

### Driving agents: herdr, not specdev

**specdev doesn't manage agents** (operator 2026-11-22; task 0054 dropped). Once `ws up` has started the crew, the orchestrator drives it with the `herdr` CLI directly: `agent prompt`, `agent wait`, `agent read`, `agent start`, and the agents' own `/new` and `/compact`. specdev's part is state (task files) and the workspace (`ws`).

- **Recipes:** the orchestrator skill (`skills/orchestrator/SKILL.md`): role prompts, the two-step wait, reports from task files, and context.
- **Reports:** workers write into the task file (`## Findings`, `## Test report`); a mailbox (`specs/swarm.md`) is later work.
- **Permissions:** the orchestrator needs `Bash(herdr *)` and `Bash(specdev *)`; the operator decides.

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

## Phase 0 trial

Run 2026-11-22 in session `specdev`, tab `crew`: orchestrator Claude Code (`orch`) driving opencode workers `coder` and `tester` (GLM-5.3, Z.AI Coding Plan) on task [0052](tasks/done/0052-ws-up-progress.md) with the raw `herdr agent` CLI. The operator had installed the claude and opencode integrations before the run. Herdr 0.9.5.

### Measured

- **Integrations report state while working.** `orch` showed `working` during its own turn; the workers went `idle → working` within seconds of a prompt. This closes the "state reporting while working" question above.
- **Delivery:** `agent prompt` returns `agent_prompted` in about 0.3 s while the agent is still `idle`, so it confirms queue admission only. `agent wait --until working --timeout 30000` right after it confirms the start.
- **No dialog blocked a worker.** opencode ran shell commands, `cargo` builds and tests, and file edits with its current config; no permission change was needed. Not yet tried: commands outside the repo or network access.
- **Timings:** smoke test (`specdev task list`, first line) 3.2 s of model time. Coder: 3 m 34 s, 6 edits, 47.3K context. Tester: 5 m 1 s, 56.2K context. Prompts were 442 and 818 characters.
- **`done` is not reliable as the finish signal.** The smoke test ended in `done`, but both task turns ended in `idle` (`working → idle`, no `done`). A wait on `--until done --until blocked` hung after coder had finished.
- **Wait recipe that works:** wait `--until working` (short timeout), then `--until idle --until done --until blocked` as a background command. Waiting on `idle` straight after a prompt returns at once (0.02 s), because the agent hasn't left `idle` yet.
- **A 1 s `agent.wait`** returns the `timeout` code after 1.05 s; `timeout_ms` has no lower bound (unlike `agent.start`'s 3000 ms).
- **`agent read`** prints plain text, not JSON, and works on an opencode pane that has finished its turn.
- **The task file was enough as the report channel.** Coder ticked Plan boxes and wrote `## Findings`; tester wrote `## Test report` with pass or fail per point and the exact error. The orchestrator read `task show --format toon`, those sections, and the diff, and read the screen only to confirm the finish and the footers. **Cost:** two worker reports pushed the task file over the 1000-word limit (1026); the orchestrator trimmed Findings at review.
- **Worker boundaries held.** Coder edited only its scope, left the full Acceptance for the orchestrator as asked, and noted that `_index.md` was dirty before it started. Tester edited no source.
- **Tester found a pre-existing `ws up` race:** in fish-shell panes the first `agent.start` fails 5 of 5 with `agent_pane_busy: … is not an available shell`, because the shell isn't ready right after `layout.apply`. It succeeded when the session server was started with `SHELL=/bin/zsh`. The tester changed that environment on its own to finish the check.

### Where the operator was needed

1. The draft approval of 0052 (by design).
2. **Finish detection:** the operator saw that coder had finished while the orchestrator's wait on `done` hung. Fixed by the wait recipe above.
3. The result acceptance of 0052 (by design).

### Prompts that worked

- **Coder:** role, task id and file, "edit only the files in its scope", "tick each Plan box", the narrow checks to run (`cargo check -p specdev`, `cargo test -p specdev ws::`), "do not run `specdev task` state commands and do not commit", and "finish with a `## Findings` section, at most 5 bullets".
- **Tester:** role, "never edit source files", the exact stand commands (`script -q ../up.log …` for a real pty, `ws status`, `ws down`, the same with `--format json`), what to inspect, and "write `## Test report` above `## Manual checks`, at most 6 bullets, pass or fail per point, the exact failing output; do not tick boxes".

### Guesses, not measured

- `done` may mean "finished, not yet seen": the operator was watching coder's pane when it went straight to `idle`. Until it is checked with an unfocused, unwatched pane, wait for `idle`, `done`, and `blocked` together.
- **Orchestrator tokens:** rough estimate, about 100–150K for the whole trial, mostly reading specs at startup and reviewing the diff. That is far less than doing the implementation itself, but the startup reading would have to be paid for by any agent. The worker contexts above are measured.

### Context resets

Measured 2026-11-22 on the `task_0052` stand for task [0053](tasks/done/0053-agent-context-and-tui-quit.md): Claude Code v2.1.323 and opencode, every command sent with `--session task_0052`.

The `ctrl+c` restart and typed `/new` and `/compact` below are measured fallbacks, not the design; the design is quit by pid (below, and `specs/swarm.md` Context lifetime).

- **opencode `/new`** via `agent prompt`: a fresh welcome screen within 4 s; same name, pane, and `idle`. herdr's `agent_session` kept the old session id: the integration doesn't report the switch.
- **opencode restart:** `agent send-keys <name> ctrl+c` returns the pane to an idle shell within about 0.75 s (`foreground_process_group_id == shell_pid`); `agent start <name> --kind opencode --pane <id>` is `idle` about 4 s later with the old conversation gone and `agent_session` `null`.
- **opencode `/compact`** via `agent prompt`: `working` at once, `idle` after 3 s; the footer went from 25.6K to 15.3K (after one follow-up turn); same name, pane, and session id; a question about files read before the compact was answered correctly.
- **Live opencode `/new` and `/clear`** (coder, same day):
  - **`/new`:** a fresh welcome screen within a few seconds, with no model turn: `agent wait --until working` timed out (8 s), and the state settled on `idle`. herdr kept the old session id.
  - **`/clear`:** not a command in opencode 2.3.2. It reached the model as the chat text `/new/clear` (the slash autocomplete mangled it): `working → done` in 3.8 s, and two entries were added to the old session.
- **Live opencode `/compact`** (coder, after 0053 Part B): `herdr agent prompt coder "/compact"`, then `working` and `done` after 4.8 s, same session id. The 76.1K conversation became 2 context entries (`compaction`, `idle`) per `GET /api/session/<id>/context`; the footer shows no count until the next turn.
- **Claude Code `/context`** via `agent prompt`: prints the full usage breakdown (`46.2k/1m tokens (5%)`); back to `idle`. Its output enters the conversation.
- **Claude Code `/compact`** via `agent prompt`: `Compacted`, `idle` after about 15 s, same name and session; the 46.2k test context barely shrank (44.3k).
- **Claude Code's status line** showed `ctx:95%` (percent remaining) after one prompt, so the status-line input carries context usage; the screen otherwise shows no token count.
- **opencode by session id** (second stand run, opencode v2.3.2):
  - **Quit by pid:** `kill -TERM <pid>`, with the pid from `herdr pane process-info --pane <id>`, stopped only that TUI in 527 ms. The pane went back to an idle shell, the other agents kept running, and the old session stayed in `session.list`. `agent start` in the same pane was `idle` after 3.9 s.
  - **First live use** (coder in session `specdev`, fish pane): the shell was idle 0.16 s after `SIGTERM`, but herdr still held the name, so `agent start` failed with `agent_name_taken`. **Wait until the name leaves `agent list`**, not only for the idle shell; then `agent start` was `idle` in 3.78 s.
  - **A worker can't clear itself.** The live tester, asked to `opencode api DELETE /api/session/<its own id>` as its last action, ran it (no output). The call **cut off its own turn** (`interrupted`, 7.4 s), and the session survived: `session.get` still returned it, herdr kept the same id, and the TUI stayed on the old conversation (139.4K → 141.0K). Clearing has to come from outside.
  - **`agent_session` is `null` after a start** until the first prompt creates the session.
  - **`DELETE /api/session/<id>`** sends that one TUI back to its welcome screen and erases the session; herdr keeps reporting the deleted id until the next prompt.
  - **`POST /api/session/<id>/prompt -d '{"text": …}'`** shows in that TUI (`delivery: "steer"`), and herdr reports `working → idle`.
  - **The footer is the last turn's total** (input + cache read + output + reasoning of the last assistant message). `session.get` tokens are a running total; `GET /api/session/<id>/context` lists messages with per-message `tokens`.
  - **`tui.command.execute` can't be called** from `opencode api` (`Operation not found`): it is a server-to-TUI event, and its commands don't include `app.exit`.
  - **`opencode api` reaches every project's sessions** on the shared background service: call it only with ids known to be the worker's.
- **herdr has no context tools:** no context size in `agent list`, and no new-session or compact method in the API. Integrations report session identity (`pane.report_agent_session`). `pane.wait_for_output` and `events.subscribe` could later confirm a finished `/compact` or replace the two-step wait.

### What the trial changed

- **The orchestrator skill** (`skills/orchestrator/SKILL.md`) holds the two-step wait, the role prompts above, and the context recipes (`/new`, `/compact`, the pid fallback).
- **`ws up` must wait for an idle shell** (`pane.process_info`) before each `agent.start`; see the race above (track `release-bugs`).
- **No specdev agent or session machinery:** herdr and the agents' own commands cover it.

## Build order

1. **Done (0049):** `crates/herdr` client with ping, version check, workspace, tab, pane, layout, agent, and snapshot calls.
2. **Done (0050, 0051):** `.ws.ron` parser and `specdev ws up|down|status`; the specdev repo moves off rmux.
3. **Done (0052, 0053):** the orchestrator drove coder and tester through herdr on real tasks (phase 0, "Phase 0 trial" above). There are no `specdev agent` commands: herdr does it (0054 dropped).
4. The two skills: `skills/orchestrator/SKILL.md` (draft, written) and the worker `crew` skill (placeholder in `skills/crew/SKILL.md`: role, orchestrator, task, reports). Bundle them in `crates/cli/src/skill.rs` once they have been used for a few more tasks.

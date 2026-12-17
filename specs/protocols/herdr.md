# herdr: the workspace protocol

How specdev uses herdr, the terminal multiplexer that hosts the crew and the operator's tabs: the client crate, the `.ws.ron` session file, and what `ws up`, `ws down` and `ws status` do, as built on 2026-12-17. How the crew works inside the workspace is in `specs/crew.md`. Code: `crates/herdr` and `src/ws/`.

## Decided

- **herdr is the runtime** for the crew and the operator's tabs. It is the operator's own tool and stays the only backend. A narrow trait that other multiplexers could implement is point 5 of `specs/tracks/refactoring.md`.
- **specdev builds and closes the workspace; it never drives agents.** `ws up`, `ws down` and `ws status` only. Prompt, wait, read, send keys and reset are `herdr` calls the orchestrator makes itself (AGENTS.md).
- **Behind the `herdr` cargo feature** of the CLI, on by default. It is the one place specdev launches agents and assumes a harness; the core stays agent-agnostic.
- **The CLI talks to herdr's socket directly.** specdev-server isn't involved, since herdr needs no credentials.
- **No shell scripts:** everything is Rust over the socket.

## The client crate (`crates/herdr`)

- **Wire:** newline-delimited JSON over a Unix socket, `{"id","method","params"}` → `{"id","result":{…}}` or `{"id","error":{"code","message"}}`. One request per connection: herdr answers the first line and closes.
- **Socket:**
  - an explicit session name (`~/.config/herdr/sessions/<name>/herdr.sock`);
  - else `HERDR_SOCKET_PATH`;
  - else `HERDR_SESSION`;
  - else the default `~/.config/herdr/herdr.sock`.
- **Version check:** `ping` returns the herdr version and its `protocol`. The client pins protocol 22 and refuses others with a clear error.
- **Types:** hand-written, only for the methods we use: ping, workspace, tab, pane, layout, agent, snapshot, session. herdr's full schema (about 110 methods) is not generated.
- **Errors:** herdr's codes stay strings next to a few typed variants, so a new code doesn't break parsing. The codes we act on are `server_not_running`, `agent_name_taken`, `agent_pane_busy`, `tab_not_found` and `timeout`.
- **A stopped session is an error, not a start.** Starting the herdr server is the caller's decision (`ws up`).

## `.ws.ron`

The per-project session file:

```ron
(
    session: "specdev",
    workspace: (label: "specdev", cwd: "."),
    environment: { "RUST_LOG": "info", "EDITOR": "hx" },
    tabs: [
        (label: "spec", layout: Cmd("specdev tui")),
        (label: "crew", focus: true, layout: Split(Right, 0.5,
            Agent(name: "orch", kind: "claude", env: { "SPECDEV_SESSION": "orch" }),
            Split(Down, 0.5,
                Agent(name: "worker-1", kind: "opencode", env: { "SPECDEV_AGENT": "worker-1" }),
                Agent(name: "worker-2", kind: "opencode", env: { "SPECDEV_AGENT": "worker-2" }),
            ),
        )),
        (label: "code", layout: Cmd("hx")),
    ],
)
```

- **Layout nodes:** `Split(Right|Down, ratio, first, second)`. The leaves are `Cmd(command)`, `Agent(name, kind, args, env)` and `Shell`. The tree maps one to one onto herdr's layout.
- **Every leaf is a shell pane.** A `Cmd` is typed into the shell, never passed as herdr's argv command, so the pane survives the command's exit and comes back usable after a restore.
- **Pane labels identify leaves:** an agent pane is labelled with its name; any other pane is `<tab>`, or `<tab>.<n>` in tree order when the tab has several panes.
- **Environment:** `environment` applies to every pane; a leaf's `env` adds to it; herdr's own `HERDR_*` variables always win.
- **Unknown fields are rejected.** Agent names match `[a-z][a-z0-9_-]{0,31}`.

## Commands

- **`ws up`:**
  1. Connect to the session; if herdr isn't running, start `herdr --session <name> server` detached and wait for `ping`.
  2. Find or create the workspace.
  3. Build each tab with one `layout.apply`.
  4. Type each `Cmd`, then start each agent, waiting for an idle shell first. Agents start last and are then waited on.
  5. Focus the marked tab and attach.

  It's idempotent: when every agent is live, it only attaches. A layout herdr restored after a restart (every pane an idle shell, no agents) is closed and built fresh. A workspace with a live agent or a busy pane is never closed; `up` names what's missing.
- **`ws down`:** stops each agent gracefully: SIGTERM to its pane's foreground processes, up to 5 s for its name to leave `agent list`, then SIGKILL. It prints the summary before anything that could kill itself. When the session holds only this workspace, it stops and deletes the session, so herdr quits and restores nothing. Otherwise it closes only this workspace.
- **`ws status`:** the workspace, tabs, panes, and agents with their states, from one `session.snapshot`.
- All three take `--format text|json|toon`.

## Gotchas

- **Agent states:** `idle`, `working`, `blocked`, `done`, `unknown`. Wait for `idle`, `done` and `blocked` together: a finished turn often ends in `idle`, not `done`.
- **`blocked` means a dialog is open.** `agent prompt` then sends nothing. A Claude Code agent in a new folder opens its trust dialog this way; answer it once in the pane.
- **`--timeout` is in milliseconds,** and waits have no default: `--timeout 3600` returns at once and looks as if the agent finished.
- **A prompt's success means it was queued,** not run. A timeout or `agent_prompt_stalled` doesn't prove it was lost; read the pane before resending.
- **A wait right after a prompt can return at once,** because the agent hasn't left `idle` yet. Wait for `working` first (short timeout), then for the finish.
- **`/new` drops the agent's name** (8 of 8 resets). Rename with `herdr agent rename <pane_id> <name>`, or `agent wait <name>` fails with `agent_not_running`.
- **Long waits end in `timeout` while the agent still works.** Check `agent_status` before treating a wait as finished.
- **A turn can end while the agent's own background job runs.** It won't resume by itself; prompt it again.
- **`agent read` fails with `agent_not_idle`** while a full-screen agent works; `--source visible` still works.
- **`agent start` needs an idle shell** (else `agent_pane_busy`). The socket's `agent.start` returns while the launch is pending; wait until the agent is idle.
- **There is no `agent stop`:** SIGTERM the agent's process, then wait until its name leaves `agent list`, or a restart gets `agent_name_taken`.
- **A pane's argv command replaces its shell:** when it exits the pane closes, and an empty tab disappears.
- **`layout.apply` takes `workspace_id` (append a tab) or `tab_id` (replace it),** never both.
- **Closing a workspace or stopping a session kills every pane process in it,** including a command running inside it.
- `agent wait` and `agent list` print verbose JSON; filter it rather than reading it whole.

## Insights

- **Integrations report state while working** (claude and opencode, installed by the operator); without them, state is read from the screen.
- **Session stop** sends SIGHUP, then SIGTERM, then SIGKILL, about 250 ms apart, pane by pane. A stopped session keeps its `session.json` and restores the layout, with every pane a bare shell. `session delete` removes it for good.
- **SIGTERM ends an agent cleanly:** opencode in about 0.1 s, Claude Code in about 1 s. herdr frees the name 0.6–1.5 s later.
- **opencode has no per-TUI control in its API** (`tui.*` are server-to-TUI events), so a reset goes through `/new` or a process restart.
- **opencode by session id** (later): `POST /api/session/<id>/prompt` reaches one TUI, and `GET /api/session/<id>/context` gives its context size. The session id is known only after the first prompt.
- **In fish panes the first `agent.start` raced the shell** right after `layout.apply`; `ws up` now waits for an idle shell.
- **herdr has no context tools:** no context size, no new-session or compact method.

## Open

- Which opencode permission settings keep a worker out of `blocked` for commands outside the repo or network access.
- Whether agents resume their conversation after a herdr restart with the integrations installed.

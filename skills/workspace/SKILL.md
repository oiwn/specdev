---
name: workspace
description: >
  Write or change a project's `.ws.ron`, the file `specdev ws up` builds a
  herdr workspace from: tabs, split layouts, commands, and the agents of a
  crew. Use when setting up a project for herdr or editing its workspace.
---

# Skill: workspace — writing `.ws.ron`

`.ws.ron` sits at the project root. `specdev ws up` reads it, starts the herdr session if needed, builds every tab, types each command into its pane, and starts the agents last. `specdev ws status` compares the file with what herdr holds, and `specdev ws down` stops each running agent gracefully (SIGTERM, wait, then SIGKILL what is left), closes the workspace, and stops and deletes the herdr session when it holds only this project's workspace (so herdr quits and restores nothing; a session with other workspaces keeps running). The format is [RON](https://github.com/ron-rs/ron); unknown fields are errors.

## Shape

```ron
(
    session: "myproj",                       // herdr session name: letters, digits, - or _
    workspace: (label: "myproj", cwd: "."),  // optional; label defaults to session, cwd to "."
    environment: { "EDITOR": "hx" },         // optional; set in every pane's shell
    tabs: [
        (label: "spec", layout: Cmd("specdev tui")),
        (label: "crew", focus: true, layout: Split(Right, 0.5,
            Agent(name: "orch", kind: "claude", env: { "SPECDEV_SESSION": "orch" }),
            Split(Down, 0.5,
                Agent(name: "worker-1", kind: "opencode", env: { "SPECDEV_SESSION": "worker-1", "SPECDEV_AGENT": "worker-1" }),
                Agent(name: "worker-2", kind: "opencode", env: { "SPECDEV_SESSION": "worker-2", "SPECDEV_AGENT": "worker-2" }),
            ),
        )),
        (label: "shell", layout: Shell),
    ],
)
```

## Layout nodes

- `Split(Right | Down, ratio, first, second)`: two panes side by side (`Right`) or stacked (`Down`). `ratio` is the first pane's share, strictly between 0 and 1. Nest splits for more panes.
- `Cmd("…")`: a shell pane with the command typed in. The shell stays when the command exits.
- `Agent(name: "…", kind: "…", args: [...], env: {...})`: an agent herdr starts and tracks. `kind` is the herdr agent kind (`claude`, `opencode`, `pi`, …); `args` are passed to the agent (optional). specdev passes `args` and `env` through unchanged. To preload an agent's prompt, model, or permissions, write the harness's own file and point at it, for example `Agent(name: "coder", kind: "opencode", args: ["--agent", "coder"])` with `.opencode/agent/coder.md`, or `env: { "OPENCODE_CONFIG": "crew/coder.json" }`.
- `Shell`: a plain shell.

## Rules `ws up` checks

- **Names:**
  - `session` is letters, digits, `-` or `_`;
  - agent names match `[a-z][a-z0-9_-]{0,31}`;
  - an agent's `kind` is not empty.
- **Tabs:**
  - at least one tab;
  - tab labels are unique and not empty;
  - at most one tab has `focus: true`.
- **Pane labels must be unique across the file.** An agent pane is labelled with its name. Any other pane is labelled with the tab label if the tab has one pane, else `<tab>.<n>` in tree order.
- **Ratios are strictly between 0 and 1,** and a `Cmd` is not empty.

## Environment

- `environment` reaches every pane in the file; an `Agent`'s or leaf's `env` adds to it and wins on conflicts. herdr's own `HERDR_*` variables always win.
- **Panes or tabs opened by hand in herdr don't get it**; neither does a session built from another `.ws.ron`. If an editor falls back to `pico` or `nano`, `EDITOR` is missing there.
- **Crew convention:** give each agent `SPECDEV_SESSION: "<its name>"`, so the call log tells its `specdev` calls apart. The name and role it works under come with each prompt instead (see the `crew` skill).

## Gotchas

- **Agents start last,** after every tab and command; `ws up` waits for each to settle and reports `ready`, `blocked` (a dialog is open in its pane: answer it there), or `not ready`.
- **Claude Code in a new folder** opens a "trust this folder" dialog and shows as `blocked`: answer it once in its pane.
- **`ws up` attaches to a live workspace and rebuilds a restored one.** If the workspace exists with its agents live, it just attaches. If herdr restored the layout after a restart (all `.ws.ron` agents gone, every pane an idle shell), `ws up` closes it and builds fresh. A workspace with any live agent or busy pane is never closed by `ws up`; `ws down && ws up` rebuilds it when you mean to.
- **The herdr window title** (shown in terminal tabs) comes from herdr's own config, `[ui] window_title` in `~/.config/herdr/config.toml` (default `"{hostname}: {workspace}"`), not from `.ws.ron`.

## Checking a file

1. Edit `.ws.ron`, then run `specdev ws status`: it parses and validates without building anything.
2. To try a layout without touching the live workspace, copy the file into a scratch directory, give it its own `session`, and run `specdev ws up --no-attach` there; finish with `specdev ws down` in the same directory, which stops the scratch crew and deletes its session when it holds only that workspace.

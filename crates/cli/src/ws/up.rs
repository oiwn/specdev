//! `specdev ws up`: build the workspace from `.ws.ron` on a fresh session,
//! then attach. No repair and no restore: an existing workspace is attached
//! to when its agents are live, else the user is told to rebuild it.

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::Serialize;
use specdev_herdr::{
    AgentStart, AgentStatus, Client, LayoutApply, LayoutNode, Snapshot,
    SplitDirection, WorkspaceCreate, start_server,
};

use super::config::{Dir, Leaf, LeafKind, Node, WsFile};
use super::progress::Progress;
use crate::Error;
use crate::output::{self, Format, Report};

/// How long `agent start` may wait for an agent to be ready.
const AGENT_READY_MS: u64 = 60_000;
/// How long a freshly spawned session server may take to answer.
const SERVER_START: Duration = Duration::from_secs(15);
/// How long one settle slice waits before the wait line is redrawn.
const SETTLE_SLICE: Duration = Duration::from_secs(1);
/// How long an `agent.start` may be retried while its pane's shell starts.
const PANE_BUSY_READY: Duration = Duration::from_secs(10);
/// How often `agent.start` is retried while herdr answers `agent_pane_busy`.
const PANE_BUSY_POLL: Duration = Duration::from_millis(200);

/// One tab to build: its layout and what runs in its panes.
#[derive(Debug, PartialEq)]
pub struct TabPlan {
    pub label: String,
    pub focus: bool,
    pub root: LayoutNode,
    /// `(pane label, command)` typed into the shell.
    pub cmds: Vec<(String, String)>,
    /// Agents to start, by pane label (= agent name).
    pub agents: Vec<AgentPlan>,
}

#[derive(Debug, PartialEq)]
pub struct AgentPlan {
    pub name: String,
    pub kind: String,
    pub args: Vec<String>,
}

/// The tabs of `.ws.ron` as herdr layouts, every pane a shell in `cwd`.
pub fn plan(file: &WsFile, cwd: &str) -> Vec<TabPlan> {
    file.tabs
        .iter()
        .map(|tab| {
            let leaves = file.leaves(tab);
            let mut next = leaves.iter();
            let root = node(&tab.layout, &mut next, cwd);
            let mut cmds = Vec::new();
            let mut agents = Vec::new();
            for leaf in &leaves {
                match &leaf.kind {
                    LeafKind::Cmd(cmd) => {
                        cmds.push((leaf.label.clone(), cmd.clone()))
                    }
                    LeafKind::Agent { name, kind, args } => {
                        agents.push(AgentPlan {
                            name: name.clone(),
                            kind: kind.clone(),
                            args: args.clone(),
                        })
                    }
                    LeafKind::Shell => {}
                }
            }
            TabPlan {
                label: tab.label.clone(),
                focus: tab.focus,
                root,
                cmds,
                agents,
            }
        })
        .collect()
}

/// Mirror the `.ws.ron` tree, taking leaves (labels and env) in tree order.
fn node<'a>(
    tree: &Node,
    leaves: &mut impl Iterator<Item = &'a Leaf>,
    cwd: &str,
) -> LayoutNode {
    match tree {
        Node::Split(dir, ratio, first, second) => LayoutNode::Split {
            direction: match dir {
                Dir::Right => SplitDirection::Right,
                Dir::Down => SplitDirection::Down,
            },
            ratio: *ratio,
            first: Box::new(node(first, leaves, cwd)),
            second: Box::new(node(second, leaves, cwd)),
        },
        _ => {
            let leaf = leaves.next().expect("one leaf per layout pane");
            LayoutNode::Pane {
                label: Some(leaf.label.clone()),
                cwd: Some(cwd.to_owned()),
                env: leaf.env.clone(),
                command: None,
                pane_id: None,
            }
        }
    }
}

/// What the session already holds of this workspace.
#[derive(Debug, PartialEq, Eq)]
pub enum Existing {
    Absent,
    /// The workspace exists and every agent in `.ws.ron` is live in it.
    Live,
    /// The workspace exists but these agents aren't running (e.g. herdr
    /// restored the layout after a restart, every pane a bare shell).
    Stale(Vec<String>),
}

pub fn existing(file: &WsFile, snapshot: &Snapshot) -> Existing {
    let label = file.workspace_label();
    let Some(ws) = snapshot.workspaces.iter().find(|w| w.label == label) else {
        return Existing::Absent;
    };
    let missing: Vec<String> = file
        .agent_names()
        .into_iter()
        .filter(|name| {
            !snapshot.agents.iter().any(|a| {
                a.workspace_id == ws.workspace_id
                    && a.name.as_deref() == Some(name.as_str())
            })
        })
        .collect();
    if missing.is_empty() {
        Existing::Live
    } else {
        Existing::Stale(missing)
    }
}

#[derive(Debug, Serialize)]
pub struct UpReport {
    pub session: String,
    pub workspace: String,
    /// What `up` did, in order.
    pub steps: Vec<String>,
    /// The command that attaches a terminal to the session.
    pub attach: String,
}

impl Report for UpReport {
    fn text(&self) -> String {
        let mut out = self.steps.join("\n");
        out.push_str(&format!("\nattach: {}", self.attach));
        out
    }
}

pub fn run(
    file: &WsFile,
    root: &Path,
    client: &Client,
    no_attach: bool,
    format: Format,
) -> Result<(), Error> {
    let label = file.workspace_label().to_owned();
    // Live progress only for humans watching a terminal; a piped or
    // machine-read report stays one block at the end.
    let live = format == Format::Text && std::io::stdout().is_terminal();
    let mut progress = Progress::new(live, std::io::stdout());

    let result = setup(file, root, client, &mut progress);
    if result.is_err() {
        // End a half-drawn wait line, or the error starts at its end.
        progress.end_line();
    }
    result?;

    if live {
        // Every step was already printed as it happened; the report would
        // only repeat them, so all that is left is the attach line.
        println!("attach: herdr session attach {}", file.session);
    } else {
        let (steps, _) = progress.into_inner();
        let report = UpReport {
            session: file.session.clone(),
            workspace: label,
            steps,
            attach: format!("herdr session attach {}", file.session),
        };
        output::emit(&report, format)?;
    }

    if !no_attach && live {
        // Replaces this process; returns only when exec fails.
        let err = Command::new(specdev_herdr::herdr_binary())
            .args(["session", "attach", &file.session])
            .exec();
        return Err(Error::Herdr(format!("attaching to herdr: {err}")));
    }
    Ok(())
}

/// Get the session and the workspace to the state `.ws.ron` describes.
fn setup<W: Write>(
    file: &WsFile,
    root: &Path,
    client: &Client,
    progress: &mut Progress<W>,
) -> Result<(), Error> {
    let label = file.workspace_label();
    match client.connect() {
        Ok(_) => {}
        Err(specdev_herdr::Error::ServerNotRunning { .. }) => {
            progress.waiting(&format!("starting herdr session {}…", file.session));
            let pong = start_server(&file.session, SERVER_START)?;
            progress.push(format!(
                "started herdr session {} (herdr {})",
                file.session, pong.version
            ));
        }
        Err(err) => return Err(err.into()),
    }

    match existing(file, &client.session_snapshot()?) {
        Existing::Live => {
            progress.push(format!("workspace {label} is up; nothing to build"))
        }
        Existing::Stale(missing) => {
            return Err(Error::Usage(format!(
                "workspace {label} exists but {} not running; rebuild it with `specdev ws down && specdev ws up`",
                missing.join(", ")
            )));
        }
        Existing::Absent => build(file, root, client, progress)?,
    }
    Ok(())
}

fn build<W: Write>(
    file: &WsFile,
    root: &Path,
    client: &Client,
    progress: &mut Progress<W>,
) -> Result<(), Error> {
    let cwd =
        std::fs::canonicalize(root.join(file.workspace_cwd())).map_err(|err| {
            Error::Config(format!(
                ".ws.ron: workspace cwd `{}`: {err}",
                file.workspace_cwd()
            ))
        })?;
    let cwd = cwd.to_string_lossy().into_owned();
    let label = file.workspace_label();

    let created = client.workspace_create(&WorkspaceCreate {
        label: Some(label.to_owned()),
        cwd: Some(cwd.clone()),
        env: BTreeMap::new(),
        focus: false,
    })?;
    let workspace_id = created.workspace.workspace_id;
    progress.push(format!(
        "created workspace {label} ({workspace_id}) in {cwd}"
    ));

    let tabs = plan(file, &cwd);
    let mut panes: BTreeMap<String, String> = BTreeMap::new();
    let mut focus_tab = None;
    for (i, tab) in tabs.iter().enumerate() {
        // The workspace's default tab is replaced by the first one; herdr
        // takes either a tab to replace or a workspace to append to.
        let (workspace, replace) = if i == 0 {
            (None, Some(created.tab.tab_id.clone()))
        } else {
            (Some(workspace_id.clone()), None)
        };
        let layout = client
            .layout_apply(&LayoutApply {
                workspace_id: workspace,
                tab_id: replace,
                tab_label: Some(tab.label.clone()),
                focus: false,
                root: tab.root.clone(),
            })
            .map_err(|err| at(&tab.label, None, err))?;
        for (pane_label, pane_id) in layout.root.panes() {
            if let (Some(l), Some(id)) = (pane_label, pane_id) {
                panes.insert(l.to_owned(), id.to_owned());
            }
        }
        if tab.focus {
            focus_tab = Some(layout.tab_id.clone());
        }
        progress.push(format!("tab {} ({})", tab.label, layout.tab_id));
    }
    let pane = |tab: &str, label: &str| {
        panes.get(label).cloned().ok_or_else(|| {
            Error::Herdr(format!(
                "{tab}/{label}: herdr returned no pane with this label"
            ))
        })
    };

    for tab in &tabs {
        for (label, cmd) in &tab.cmds {
            client
                .pane_send_input(&pane(&tab.label, label)?, cmd, &["enter"])
                .map_err(|err| at(&tab.label, Some(label), err))?;
            progress.push(format!("  {label}: {cmd}"));
        }
    }
    // The socket's `agent.start` returns while the launch is still pending
    // (unlike the `herdr agent start` CLI), so launch every agent first,
    // then wait for each to settle and report the state it settled in.
    // A fresh pane's shell may still be starting (fish is slow to draw its
    // prompt), and `agent.start` refuses a pane that is not yet an available
    // shell (`agent_pane_busy`): retry on exactly that answer. herdr's own
    // check is the only reliable one; matching the shell and foreground pids
    // (`pane.process_info`) was already true while herdr still refused.
    for tab in &tabs {
        for agent in &tab.agents {
            let pane_id = pane(&tab.label, &agent.name)?;
            start_when_ready(
                || {
                    client
                        .agent_start(&AgentStart {
                            name: agent.name.clone(),
                            kind: agent.kind.clone(),
                            pane_id: pane_id.clone(),
                            args: agent.args.clone(),
                            timeout_ms: Some(AGENT_READY_MS),
                        })
                        .map(|_| ())
                },
                std::thread::sleep,
                PANE_BUSY_READY,
            )
            .map_err(|err| match err {
                PaneBusy::Herdr(err) => at(&tab.label, Some(&agent.name), err),
                PaneBusy::Slow => Error::Herdr(format!(
                    "{}/{}: pane {pane_id} is not at a shell prompt after {} s",
                    tab.label,
                    agent.name,
                    PANE_BUSY_READY.as_secs()
                )),
            })?;
        }
    }
    for tab in &tabs {
        for agent in &tab.agents {
            let state = settle(progress, client, &agent.name, &agent.kind)
                .map_err(|err| at(&tab.label, Some(&agent.name), err))?;
            progress
                .push(format!("  {}: {} agent {state}", agent.name, agent.kind));
        }
    }

    if let Some(tab_id) = focus_tab {
        client.tab_focus(&tab_id)?;
    }
    client.workspace_focus(&workspace_id)?;
    Ok(())
}

/// Why the retried `agent.start` stopped short.
#[derive(Debug)]
enum PaneBusy {
    /// `agent_start` failed with an error other than `agent_pane_busy`.
    Herdr(specdev_herdr::Error),
    /// herdr still answered `agent_pane_busy` after the cap.
    Slow,
}

/// Retry `agent.start` while herdr answers `agent_pane_busy`: a fresh pane's
/// shell has not reached a state herdr accepts as an available shell yet.
/// Any other answer (success or error) ends the loop at once. `pause` is
/// `thread::sleep` in production, a recorder in tests; it is only called
/// while the pane is busy and the cap is not spent.
fn start_when_ready(
    mut start: impl FnMut() -> Result<(), specdev_herdr::Error>,
    mut pause: impl FnMut(Duration),
    limit: Duration,
) -> Result<(), PaneBusy> {
    let mut waited = Duration::ZERO;
    loop {
        match start() {
            Ok(()) => return Ok(()),
            Err(err) if err.is(specdev_herdr::code::AGENT_PANE_BUSY) => {
                if waited >= limit {
                    return Err(PaneBusy::Slow);
                }
                let step = PANE_BUSY_POLL.min(limit - waited);
                pause(step);
                waited += step;
            }
            Err(err) => return Err(PaneBusy::Herdr(err)),
        }
    }
}

/// Wait until a launched agent is idle, blocked, or done, and describe it.
/// Not settling in time is reported, not an error: the agent may be slow.
/// The wait runs in 1 s slices, redrawing the agent's wait line each
/// second (live mode) instead of sitting silent for the whole cap.
fn settle<W: Write>(
    progress: &mut Progress<W>,
    client: &Client,
    name: &str,
    kind: &str,
) -> Result<String, specdev_herdr::Error> {
    let until = [AgentStatus::Idle, AgentStatus::Blocked, AgentStatus::Done];
    let mut waited = Duration::ZERO;
    loop {
        match client.agent_wait(name, &until, SETTLE_SLICE) {
            Ok(()) => break,
            Err(err) if err.is(specdev_herdr::code::TIMEOUT) => {
                waited += SETTLE_SLICE;
                if waited.as_millis() >= u128::from(AGENT_READY_MS) {
                    return Ok(format!(
                        "launched, not ready after {} s",
                        AGENT_READY_MS / 1000
                    ));
                }
                progress.waiting(&format!(
                    "  {name}: waiting for {kind}… {} s",
                    waited.as_secs()
                ));
            }
            Err(err) => return Err(err),
        }
    }
    Ok(match client.agent_get(name)?.agent_status {
        AgentStatus::Idle => "ready (idle)".into(),
        AgentStatus::Blocked => {
            "blocked: a dialog is open in its pane (answer it, or adjust the agent's permissions)"
                .into()
        }
        AgentStatus::Done => "done".into(),
        other => format!("{other:?}").to_lowercase(),
    })
}

/// A herdr error, prefixed with the `.ws.ron` place it came from.
fn at(tab: &str, label: Option<&str>, err: specdev_herdr::Error) -> Error {
    match label {
        Some(label) => Error::Herdr(format!("{tab}/{label}: {err}")),
        None => Error::Herdr(format!("tab {tab}: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"(
    session: "specdev",
    environment: { "RUST_LOG": "info" },
    tabs: [
        (label: "spec", layout: Cmd("specdev tui")),
        (label: "crew", focus: true, layout: Split(Right, 0.5,
            Agent(name: "orch", kind: "claude"),
            Split(Down, 0.5,
                Agent(name: "coder", kind: "opencode", env: { "SPECDEV_SESSION": "coder" }),
                Shell,
            ),
        )),
    ],
)"#;

    fn pane(label: &str, env: &[(&str, &str)]) -> LayoutNode {
        LayoutNode::Pane {
            label: Some(label.into()),
            cwd: Some("/repo".into()),
            env: env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            command: None,
            pane_id: None,
        }
    }

    #[test]
    fn plans_layouts_commands_and_agents() {
        let file = WsFile::parse(FILE).unwrap();
        let tabs = plan(&file, "/repo");
        assert_eq!(tabs.len(), 2);

        assert_eq!(tabs[0].root, pane("spec", &[("RUST_LOG", "info")]));
        assert_eq!(
            tabs[0].cmds,
            [("spec".to_string(), "specdev tui".to_string())]
        );
        assert!(tabs[0].agents.is_empty());

        let crew = &tabs[1];
        assert!(crew.focus);
        assert_eq!(
            crew.root,
            LayoutNode::Split {
                direction: SplitDirection::Right,
                ratio: 0.5,
                first: Box::new(pane("orch", &[("RUST_LOG", "info")])),
                second: Box::new(LayoutNode::Split {
                    direction: SplitDirection::Down,
                    ratio: 0.5,
                    first: Box::new(pane(
                        "coder",
                        &[("RUST_LOG", "info"), ("SPECDEV_SESSION", "coder")]
                    )),
                    second: Box::new(pane("crew.3", &[("RUST_LOG", "info")])),
                }),
            }
        );
        assert!(crew.cmds.is_empty());
        let names: Vec<_> = crew.agents.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["orch", "coder"]);
    }

    fn snapshot(json: &str) -> Snapshot {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn existing_workspace_states() {
        let file = WsFile::parse(FILE).unwrap();
        let none = snapshot(
            r#"{"workspaces": [{"workspace_id": "w1", "label": "other"}]}"#,
        );
        assert_eq!(existing(&file, &none), Existing::Absent);

        let live = snapshot(
            r#"{"workspaces": [{"workspace_id": "w1", "label": "specdev"}],
                "agents": [{"name": "orch", "workspace_id": "w1"}, {"name": "coder", "workspace_id": "w1"}]}"#,
        );
        assert_eq!(existing(&file, &live), Existing::Live);

        // After a restart herdr restores the layout but no agents; an agent of
        // the same name in another workspace doesn't count.
        let restored = snapshot(
            r#"{"workspaces": [{"workspace_id": "w1", "label": "specdev"}],
                "agents": [{"name": "orch", "workspace_id": "w2"}]}"#,
        );
        assert_eq!(
            existing(&file, &restored),
            Existing::Stale(vec!["orch".into(), "coder".into()])
        );
    }

    /// herdr's "this pane is not an available shell yet" answer.
    fn pane_busy() -> specdev_herdr::Error {
        specdev_herdr::Error::Herdr {
            code: specdev_herdr::code::AGENT_PANE_BUSY.into(),
            message: "agent target pane w1:p2 is not an available shell".into(),
        }
    }

    #[test]
    fn an_agent_starts_at_once_when_the_pane_is_ready() {
        let mut calls = 0;
        let result = start_when_ready(
            || {
                calls += 1;
                Ok(())
            },
            |_| panic!("no pause once the start is accepted"),
            PANE_BUSY_READY,
        );
        assert!(result.is_ok());
        assert_eq!(calls, 1);
    }

    #[test]
    fn an_agent_start_retries_while_herdr_says_the_pane_is_busy() {
        // The fish-shell race: refused for two answers, then accepted.
        let mut calls = 0;
        let mut pauses = Vec::new();
        let result = start_when_ready(
            || {
                calls += 1;
                if calls < 3 { Err(pane_busy()) } else { Ok(()) }
            },
            |step| pauses.push(step),
            PANE_BUSY_READY,
        );
        assert!(result.is_ok());
        assert_eq!(calls, 3);
        assert_eq!(pauses, [PANE_BUSY_POLL, PANE_BUSY_POLL]);
    }

    #[test]
    fn an_agent_start_that_stays_busy_times_out() {
        let mut calls = 0;
        let mut pauses = Vec::new();
        let result = start_when_ready(
            || {
                calls += 1;
                Err(pane_busy())
            },
            |step| pauses.push(step),
            Duration::from_millis(500),
        );
        assert!(matches!(result, Err(PaneBusy::Slow)));
        // Retried until the cap, never sleeping past it.
        assert_eq!(calls, 4);
        assert_eq!(
            pauses,
            [
                Duration::from_millis(200),
                Duration::from_millis(200),
                Duration::from_millis(100),
            ]
        );
    }

    #[test]
    fn another_start_error_ends_the_retries() {
        let mut calls = 0;
        let result = start_when_ready(
            || {
                calls += 1;
                if calls == 1 {
                    Err(pane_busy())
                } else {
                    Err(specdev_herdr::Error::Herdr {
                        code: specdev_herdr::code::AGENT_NAME_TAKEN.into(),
                        message: "an agent named orch already exists".into(),
                    })
                }
            },
            |_| {},
            PANE_BUSY_READY,
        );
        assert!(matches!(result, Err(PaneBusy::Herdr(_))));
        assert_eq!(calls, 2);
    }
}

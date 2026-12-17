//! `specdev ws down`: stop each running crew agent gracefully (SIGTERM, wait
//! for its name to leave `agent list`, then SIGKILL what is left), close the
//! workspace, and — when the session holds only this project's workspace —
//! stop and delete the session so herdr quits and restores nothing. A session
//! that also holds other workspaces is left running.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Serialize;
use specdev_herdr::{Agent, Client, ProcessInfo};

use super::config::WsFile;
use crate::Error;
use crate::output::{self, Format, Report};

/// How long an agent gets to exit after SIGTERM before SIGKILL.
const AGENT_STOP_WAIT: Duration = Duration::from_secs(5);
/// How often `agent list` is checked while waiting for an agent to leave.
const AGENT_STOP_POLL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DownReport {
    pub session: String,
    pub workspace: String,
    /// One entry per running crew agent, in `.ws.ron` order.
    pub agents: Vec<AgentStop>,
    /// The closed workspace's id; `None` when there was nothing to close.
    pub closed: Option<String>,
    /// Whether the session's server was running.
    pub running: bool,
    /// Whether the session held only this workspace and is being stopped
    /// and deleted, so herdr quits and restores nothing.
    pub stops_session: bool,
    /// Labels of other workspaces that keep the session running.
    pub other_workspaces: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentStop {
    pub name: String,
    pub outcome: StopOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StopOutcome {
    Stopped,
    Killed,
}

impl Report for DownReport {
    fn text(&self) -> String {
        let mut lines: Vec<String> = self
            .agents
            .iter()
            .map(|agent| {
                let outcome = match agent.outcome {
                    StopOutcome::Stopped => "stopped",
                    StopOutcome::Killed => "killed",
                };
                format!("{}: {outcome}", agent.name)
            })
            .collect();
        let tail = match (&self.closed, self.running) {
            (Some(id), _) if self.stops_session => format!(
                "closing workspace {} ({id}); stopping and deleting herdr session {}",
                self.workspace, self.session
            ),
            (Some(id), _) => format!(
                "closing workspace {} ({id}); herdr session {} holds other workspaces, so it keeps running",
                self.workspace, self.session
            ),
            (None, true) => format!(
                "no workspace {} in session {}; nothing to close",
                self.workspace, self.session
            ),
            (None, false) => format!(
                "herdr session {} is stopped; nothing to close",
                self.session
            ),
        };
        lines.push(tail);
        lines.join("\n")
    }
}

/// Sending a signal to a process. Production runs `kill` (no extra crate);
/// tests record the calls.
trait SignalSender {
    fn send(&self, pid: u32, signal: Signal);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signal {
    Term,
    Kill,
}

struct KillCommand;

impl SignalSender for KillCommand {
    fn send(&self, pid: u32, signal: Signal) {
        let flag = match signal {
            Signal::Term => "-TERM",
            Signal::Kill => "-KILL",
        };
        let _ = Command::new("kill")
            .args([flag, &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Stopping and deleting the session. Production runs herdr's CLI; tests
/// record the calls.
trait SessionControl {
    fn stop(&self, session: &str) -> Result<(), specdev_herdr::Error>;
    fn delete(&self, session: &str) -> Result<(), specdev_herdr::Error>;
}

struct HerdrSession;

impl SessionControl for HerdrSession {
    fn stop(&self, session: &str) -> Result<(), specdev_herdr::Error> {
        specdev_herdr::stop_session(session)
    }

    fn delete(&self, session: &str) -> Result<(), specdev_herdr::Error> {
        specdev_herdr::delete_session(session)
    }
}

pub fn run(file: &WsFile, client: &Client, format: Format) -> Result<(), Error> {
    let signals = KillCommand;
    let sessions = HerdrSession;
    let mut pause = |step: Duration| std::thread::sleep(step);
    let mut emit = |report: &DownReport, format: Format| {
        let result = output::emit(report, format);
        // The summary must be on screen before a session stop kills this
        // process when `ws down` runs inside the session.
        let _ = std::io::stdout().flush();
        result
    };
    run_with(
        file, client, format, &signals, &sessions, &mut pause, &mut emit,
    )
}

fn run_with(
    file: &WsFile,
    client: &Client,
    format: Format,
    signals: &dyn SignalSender,
    sessions: &dyn SessionControl,
    pause: &mut dyn FnMut(Duration),
    emit: &mut dyn FnMut(&DownReport, Format) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut report = DownReport {
        session: file.session.clone(),
        workspace: file.workspace_label().to_owned(),
        agents: Vec::new(),
        closed: None,
        running: true,
        stops_session: false,
        other_workspaces: Vec::new(),
    };
    match client.connect() {
        Ok(_) => {}
        Err(specdev_herdr::Error::ServerNotRunning { .. }) => {
            report.running = false;
            return emit(&report, format);
        }
        Err(err) => return Err(err.into()),
    }
    let workspaces = client.workspace_list()?;
    let mut close_workspace = None;
    if let Some(ws) = workspaces.iter().find(|w| w.label == report.workspace) {
        let running = client.agent_list()?;
        for name in file.agent_names() {
            let Some(agent) = running.iter().find(|a| {
                a.workspace_id == ws.workspace_id
                    && a.name.as_deref() == Some(name.as_str())
            }) else {
                continue;
            };
            let stop = stop_agent(client, signals, pause, &name, agent)?;
            report.agents.push(stop);
        }
        report.closed = Some(ws.workspace_id.clone());
        report.other_workspaces = workspaces
            .iter()
            .filter(|w| w.workspace_id != ws.workspace_id)
            .map(|w| w.label.clone())
            .collect();
        if report.other_workspaces.is_empty() {
            report.stops_session = true;
        } else {
            close_workspace = Some(ws.workspace_id.clone());
        }
    }
    // Print before the request that may kill this process: a `ws down`
    // running in the workspace dies when the workspace closes, and one
    // running in the session dies when the session stops.
    emit(&report, format)?;
    if report.stops_session {
        sessions.stop(&file.session)?;
        sessions.delete(&file.session)?;
    } else if let Some(workspace_id) = close_workspace {
        client.workspace_close(&workspace_id)?;
    }
    Ok(())
}

/// One agent: SIGTERM its foreground process, wait up to `AGENT_STOP_WAIT`
/// until its name leaves `agent list`, then SIGKILL what is left.
fn stop_agent(
    client: &Client,
    signals: &dyn SignalSender,
    pause: &mut dyn FnMut(Duration),
    name: &str,
    agent: &Agent,
) -> Result<AgentStop, Error> {
    let info = client.pane_process_info(&agent.pane_id)?;
    let term_pids = foreground_pids(&info);
    for pid in &term_pids {
        signals.send(*pid, Signal::Term);
    }
    let mut waited = Duration::ZERO;
    loop {
        if !listed(client, &agent.workspace_id, name)? {
            return Ok(AgentStop {
                name: name.to_owned(),
                outcome: StopOutcome::Stopped,
            });
        }
        if waited >= AGENT_STOP_WAIT {
            break;
        }
        let step = AGENT_STOP_POLL.min(AGENT_STOP_WAIT - waited);
        pause(step);
        waited += step;
    }
    let mut kill_pids = term_pids;
    if let Ok(info) = client.pane_process_info(&agent.pane_id) {
        for pid in foreground_pids(&info) {
            if !kill_pids.contains(&pid) {
                kill_pids.push(pid);
            }
        }
    }
    for pid in kill_pids {
        signals.send(pid, Signal::Kill);
    }
    Ok(AgentStop {
        name: name.to_owned(),
        outcome: StopOutcome::Killed,
    })
}

fn listed(
    client: &Client,
    workspace_id: &str,
    name: &str,
) -> Result<bool, specdev_herdr::Error> {
    Ok(client
        .agent_list()?
        .iter()
        .any(|a| a.workspace_id == workspace_id && a.name.as_deref() == Some(name)))
}

/// The pane's foreground process ids, never its shell.
fn foreground_pids(info: &ProcessInfo) -> Vec<u32> {
    let mut pids: Vec<u32> = info
        .foreground_processes
        .iter()
        .map(|p| p.pid)
        .filter(|pid| Some(*pid) != info.shell_pid)
        .collect();
    if pids.is_empty()
        && !info.at_shell()
        && let Some(pgid) = info.foreground_process_group_id
        && Some(pgid) != info.shell_pid
    {
        pids.push(pgid);
    }
    pids.sort_unstable();
    pids.dedup();
    pids
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};

    use super::*;
    use crate::ws::test_herdr::{FakeHerdr, pong, process_info};

    const FILE: &str = r#"(
    session: "wstest",
    tabs: [
        (label: "crew", layout: Split(Right, 0.5,
            Agent(name: "orch", kind: "claude"),
            Agent(name: "coder", kind: "opencode"),
        )),
    ],
)"#;

    #[derive(Default)]
    struct State {
        workspaces: Vec<(String, String)>,
        agents: Vec<(String, String, String)>,
        panes: HashMap<String, (u32, Option<u32>)>,
        closed: Vec<String>,
    }

    impl State {
        fn workspace(id: &str, label: &str) -> Self {
            Self {
                workspaces: vec![(id.into(), label.into())],
                ..Self::default()
            }
        }

        fn agent(mut self, name: &str, workspace_id: &str, pane_id: &str) -> Self {
            self.agents
                .push((name.into(), workspace_id.into(), pane_id.into()));
            self
        }

        fn pane(
            mut self,
            pane_id: &str,
            shell_pid: u32,
            foreground: Option<u32>,
        ) -> Self {
            self.panes.insert(pane_id.into(), (shell_pid, foreground));
            self
        }

        fn remove_agent_by_pid(&mut self, pid: u32) {
            let pane = self
                .panes
                .iter()
                .find(|(_, (_, fg))| *fg == Some(pid))
                .map(|(pane, _)| pane.clone());
            if let Some(pane) = pane {
                self.agents.retain(|(_, _, agent_pane)| *agent_pane != pane);
            }
        }
    }

    fn fake(state: Arc<Mutex<State>>) -> FakeHerdr {
        FakeHerdr::start(move |method, params| {
            let mut state = state.lock().unwrap();
            match method {
                "ping" => pong(),
                "workspace.list" => {
                    let workspaces: Vec<Value> = state
                        .workspaces
                        .iter()
                        .map(|(id, label)| {
                            json!({ "workspace_id": id, "label": label })
                        })
                        .collect();
                    json!({ "type": "workspace_list", "workspaces": workspaces })
                }
                "workspace.close" => {
                    let id = params["workspace_id"].as_str().unwrap().to_owned();
                    state.closed.push(id);
                    json!({ "type": "ok" })
                }
                "agent.list" => {
                    let agents: Vec<Value> = state
                        .agents
                        .iter()
                        .map(|(name, workspace_id, pane_id)| {
                            json!({
                                "name": name,
                                "workspace_id": workspace_id,
                                "pane_id": pane_id,
                                "tab_id": "w1:t1",
                                "agent_status": "idle",
                            })
                        })
                        .collect();
                    json!({ "type": "agent_list", "agents": agents })
                }
                "pane.process_info" => {
                    let pane = params["pane_id"].as_str().unwrap();
                    let (shell, fg) =
                        state.panes.get(pane).copied().unwrap_or((100, None));
                    process_info(pane, shell, fg)
                }
                other => panic!("unexpected herdr method {other}"),
            }
        })
    }

    struct FakeSignals {
        state: Arc<Mutex<State>>,
        log: Arc<Mutex<Vec<(u32, Signal)>>>,
        graceful: Vec<u32>,
    }

    impl SignalSender for FakeSignals {
        fn send(&self, pid: u32, signal: Signal) {
            self.log.lock().unwrap().push((pid, signal));
            let mut state = self.state.lock().unwrap();
            match signal {
                Signal::Term if self.graceful.contains(&pid) => {
                    state.remove_agent_by_pid(pid)
                }
                Signal::Kill => state.remove_agent_by_pid(pid),
                Signal::Term => {}
            }
        }
    }

    struct FakeSessions {
        events: Arc<Mutex<Vec<String>>>,
    }

    impl SessionControl for FakeSessions {
        fn stop(&self, session: &str) -> Result<(), specdev_herdr::Error> {
            self.events.lock().unwrap().push(format!("stop:{session}"));
            Ok(())
        }

        fn delete(&self, session: &str) -> Result<(), specdev_herdr::Error> {
            self.events
                .lock()
                .unwrap()
                .push(format!("delete:{session}"));
            Ok(())
        }
    }

    struct Run {
        report: DownReport,
        events: Vec<String>,
        signals: Vec<(u32, Signal)>,
        pauses: usize,
        closed: Vec<String>,
    }

    fn run_down(state: State, graceful: Vec<u32>) -> Run {
        let state = Arc::new(Mutex::new(state));
        let fake = fake(Arc::clone(&state));
        let client = fake.client();
        let signals = FakeSignals {
            state: Arc::clone(&state),
            log: Arc::new(Mutex::new(Vec::new())),
            graceful,
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let sessions = FakeSessions {
            events: Arc::clone(&events),
        };
        let file = WsFile::parse(FILE).unwrap();
        let mut report_slot = None;
        let mut pauses = 0;
        let mut emit = |report: &DownReport, _format: Format| {
            events.lock().unwrap().push("emit".into());
            report_slot = Some(report.clone());
            Ok(())
        };
        run_with(
            &file,
            &client,
            Format::Text,
            &signals,
            &sessions,
            &mut |_| pauses += 1,
            &mut emit,
        )
        .unwrap();
        let report = report_slot.expect("report emitted");
        Run {
            report,
            events: events.lock().unwrap().clone(),
            signals: signals.log.lock().unwrap().clone(),
            pauses,
            closed: state.lock().unwrap().closed.clone(),
        }
    }

    #[test]
    fn stops_an_agent_gracefully_then_kills_what_is_left() {
        let state = State::workspace("w1", "wstest")
            .agent("orch", "w1", "w1:p1")
            .agent("coder", "w1", "w1:p2")
            .pane("w1:p1", 200, Some(101))
            .pane("w1:p2", 201, Some(102));
        let run = run_down(state, vec![102]);
        assert_eq!(
            run.signals,
            vec![
                (101, Signal::Term),
                (101, Signal::Kill),
                (102, Signal::Term),
            ]
        );
        assert_eq!(run.pauses, 50);
        assert_eq!(
            run.report.agents,
            vec![
                AgentStop {
                    name: "orch".into(),
                    outcome: StopOutcome::Killed,
                },
                AgentStop {
                    name: "coder".into(),
                    outcome: StopOutcome::Stopped,
                },
            ]
        );
        let text = run.report.text();
        assert!(text.contains("orch: killed"), "{text}");
        assert!(text.contains("coder: stopped"), "{text}");
    }

    #[test]
    fn stops_and_deletes_the_session_only_when_it_holds_nothing_else() {
        let state = State::workspace("w1", "wstest").agent("orch", "w1", "w1:p1");
        let run = run_down(state.pane("w1:p1", 200, Some(101)), vec![101]);
        assert!(run.report.stops_session);
        assert_eq!(run.report.closed.as_deref(), Some("w1"));
        // Stopping the session ends the workspace; no separate close call.
        assert!(run.closed.is_empty());
        // The summary is printed before the stop request: a `ws down`
        // running inside the session dies when the session stops.
        assert_eq!(run.events, ["emit", "stop:wstest", "delete:wstest"]);
        let text = run.report.text();
        assert!(text.contains("orch: stopped"), "{text}");
        assert!(
            text.contains(
                "closing workspace wstest (w1); stopping and deleting herdr session wstest"
            ),
            "{text}"
        );
    }

    #[test]
    fn leaves_the_session_running_when_it_holds_other_workspaces() {
        let mut state = State::workspace("w1", "wstest");
        state.workspaces.push(("w2".into(), "other".into()));
        let run = run_down(state, vec![]);
        assert!(!run.report.stops_session);
        assert_eq!(run.report.other_workspaces, ["other"]);
        assert_eq!(run.report.closed.as_deref(), Some("w1"));
        assert_eq!(run.closed, ["w1"]);
        assert_eq!(run.events, ["emit"]);
        let text = run.report.text();
        assert!(
            text.contains(
                "closing workspace wstest (w1); herdr session wstest holds other workspaces, so it keeps running"
            ),
            "{text}"
        );
    }
}

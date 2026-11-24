//! `specdev ws status`: `.ws.ron` next to what the herdr session holds,
//! from one `session.snapshot` call.

use serde::Serialize;
use specdev_herdr::{AgentStatus, Snapshot};

use super::config::{LeafKind, WsFile};
use crate::output::Report;

#[derive(Debug, Serialize)]
pub struct WsStatus {
    pub session: String,
    /// Whether the session's herdr server answers.
    pub running: bool,
    pub herdr_version: Option<String>,
    pub workspace: String,
    pub workspace_id: Option<String>,
    pub tabs: Vec<TabStatus>,
    /// Panes in the workspace that `.ws.ron` doesn't describe (label or id).
    pub extra_panes: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct TabStatus {
    pub label: String,
    pub tab_id: Option<String>,
    pub panes: Vec<PaneStatus>,
}

#[derive(Debug, Serialize)]
pub struct PaneStatus {
    pub label: String,
    pub kind: &'static str,
    pub pane_id: Option<String>,
    /// For agent leaves: herdr's state when the agent is live.
    pub agent: Option<AgentStatus>,
}

impl WsStatus {
    /// Compare `.ws.ron` with the session; `None` means the server is stopped.
    pub fn build(file: &WsFile, snapshot: Option<&Snapshot>) -> Self {
        let label = file.workspace_label().to_owned();
        let workspace =
            snapshot.and_then(|s| s.workspaces.iter().find(|w| w.label == label));
        let workspace_id = workspace.map(|w| w.workspace_id.clone());
        let in_ws = |id: &str| workspace_id.as_deref() == Some(id);

        let (tabs, panes, agents) = match snapshot {
            Some(s) => (
                s.tabs.iter().filter(|t| in_ws(&t.workspace_id)).collect(),
                s.panes.iter().filter(|p| in_ws(&p.workspace_id)).collect(),
                s.agents.iter().filter(|a| in_ws(&a.workspace_id)).collect(),
            ),
            None => (Vec::new(), Vec::new(), Vec::new()),
        };

        let mut known = Vec::new();
        let tab_status = file
            .tabs
            .iter()
            .map(|tab| TabStatus {
                label: tab.label.clone(),
                tab_id: tabs
                    .iter()
                    .find(|t| t.label == tab.label)
                    .map(|t| t.tab_id.clone()),
                panes: file
                    .leaves(tab)
                    .into_iter()
                    .map(|leaf| {
                        known.push(leaf.label.clone());
                        let pane = panes.iter().find(|p| {
                            p.label.as_deref() == Some(leaf.label.as_str())
                        });
                        let agent = match &leaf.kind {
                            LeafKind::Agent { name, .. } => agents
                                .iter()
                                .find(|a| a.name.as_deref() == Some(name.as_str()))
                                .map(|a| a.agent_status),
                            _ => None,
                        };
                        PaneStatus {
                            kind: leaf.kind.as_str(),
                            pane_id: pane.map(|p| p.pane_id.clone()),
                            agent,
                            label: leaf.label,
                        }
                    })
                    .collect(),
            })
            .collect();

        let extra_panes = panes
            .iter()
            .filter(|p| !p.label.as_ref().is_some_and(|l| known.contains(l)))
            .map(|p| p.label.clone().unwrap_or_else(|| p.pane_id.clone()))
            .collect();

        Self {
            session: file.session.clone(),
            running: snapshot.is_some(),
            herdr_version: snapshot.map(|s| s.version.clone()),
            workspace: label,
            workspace_id,
            tabs: tab_status,
            extra_panes,
        }
    }
}

impl Report for WsStatus {
    fn text(&self) -> String {
        let mut out = match &self.herdr_version {
            Some(version) => {
                format!("session {}: running (herdr {version})", self.session)
            }
            None => format!(
                "session {}: stopped — `specdev ws up` starts it",
                self.session
            ),
        };
        if !self.running {
            return out;
        }
        match &self.workspace_id {
            Some(id) => {
                out.push_str(&format!("\nworkspace {}: {id}", self.workspace))
            }
            None => {
                out.push_str(&format!("\nworkspace {}: missing", self.workspace));
                return out;
            }
        }
        for tab in &self.tabs {
            let state = tab.tab_id.as_deref().unwrap_or("missing");
            out.push_str(&format!("\n  tab {}: {state}", tab.label));
            for pane in &tab.panes {
                let id = pane.pane_id.as_deref().unwrap_or("missing");
                out.push_str(&format!(
                    "\n    {:<10} {:<8} {}",
                    pane.label, id, pane.kind
                ));
                if pane.kind == "agent" {
                    match pane.agent {
                        Some(status) => {
                            out.push_str(&format!(" {}", agent_word(status)))
                        }
                        None => out.push_str(" not running"),
                    }
                }
            }
        }
        if !self.extra_panes.is_empty() {
            out.push_str(&format!(
                "\nnot in .ws.ron: {}",
                self.extra_panes.join(", ")
            ));
        }
        out
    }
}

fn agent_word(status: AgentStatus) -> &'static str {
    match status {
        AgentStatus::Idle => "idle",
        AgentStatus::Working => "working",
        AgentStatus::Blocked => "blocked",
        AgentStatus::Done => "done",
        AgentStatus::Unknown => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"(
    session: "specdev",
    tabs: [
        (label: "spec", layout: Cmd("specdev tui")),
        (label: "crew", layout: Split(Right, 0.5,
            Agent(name: "orch", kind: "claude"),
            Agent(name: "coder", kind: "opencode"),
        )),
    ],
)"#;

    /// Shaped like a herdr 0.9.5 snapshot: the `crew` tab with both panes,
    /// one live agent, a stray pane, and another workspace that must not count.
    const SNAPSHOT: &str = r#"{
        "version": "0.9.5", "protocol": 22,
        "workspaces": [
            {"workspace_id": "w1", "label": "specdev"},
            {"workspace_id": "w2", "label": "other"}
        ],
        "tabs": [
            {"tab_id": "w1:t2", "workspace_id": "w1", "label": "crew"},
            {"tab_id": "w2:t1", "workspace_id": "w2", "label": "spec"}
        ],
        "panes": [
            {"pane_id": "w1:p2", "workspace_id": "w1", "tab_id": "w1:t2", "label": "orch"},
            {"pane_id": "w1:p3", "workspace_id": "w1", "tab_id": "w1:t2", "label": "coder"},
            {"pane_id": "w1:p9", "workspace_id": "w1", "tab_id": "w1:t2", "label": null},
            {"pane_id": "w2:p1", "workspace_id": "w2", "tab_id": "w2:t1", "label": "spec"}
        ],
        "agents": [
            {"name": "coder", "agent": "opencode", "agent_status": "idle",
             "pane_id": "w1:p3", "tab_id": "w1:t2", "workspace_id": "w1"},
            {"name": "orch", "agent": "claude", "agent_status": "working",
             "pane_id": "w2:p1", "tab_id": "w2:t1", "workspace_id": "w2"}
        ],
        "layouts": []
    }"#;

    #[test]
    fn compares_file_with_snapshot() {
        let file = WsFile::parse(FILE).unwrap();
        let snapshot: Snapshot = serde_json::from_str(SNAPSHOT).unwrap();
        let status = WsStatus::build(&file, Some(&snapshot));

        assert_eq!(status.workspace_id.as_deref(), Some("w1"));
        assert_eq!(
            status.tabs[0].tab_id, None,
            "spec lives only in another workspace"
        );
        assert_eq!(status.tabs[1].tab_id.as_deref(), Some("w1:t2"));
        let crew = &status.tabs[1].panes;
        assert_eq!(crew[0].pane_id.as_deref(), Some("w1:p2"));
        assert_eq!(crew[0].agent, None, "orch runs in another workspace");
        assert_eq!(crew[1].agent, Some(AgentStatus::Idle));
        assert_eq!(status.extra_panes, ["w1:p9"]);

        let text = status.text();
        assert!(
            text.contains("session specdev: running (herdr 0.9.5)"),
            "{text}"
        );
        assert!(text.contains("tab spec: missing"), "{text}");
        assert!(
            text.contains("orch") && text.contains("not running"),
            "{text}"
        );
        assert!(text.contains("not in .ws.ron: w1:p9"), "{text}");
    }

    #[test]
    fn stopped_session() {
        let file = WsFile::parse(FILE).unwrap();
        let status = WsStatus::build(&file, None);
        assert!(!status.running);
        assert_eq!(status.workspace_id, None);
        assert!(status.text().starts_with("session specdev: stopped"));
    }
}

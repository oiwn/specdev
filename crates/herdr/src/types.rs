//! Request params and response shapes for the herdr methods specdev uses.
//! Responses tolerate missing optional fields and ignore unknown ones, so
//! herdr adding fields never breaks decoding; the protocol check at connect
//! guards real changes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// herdr's agent state. Unknown future values decode as `Unknown`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    Idle,
    Working,
    Blocked,
    Done,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDirection {
    Right,
    Down,
}

/// A tab's layout tree, as `layout.apply` takes it and returns it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum LayoutNode {
    Pane {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
        /// argv that replaces the pane's shell; the pane closes when it exits.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<Vec<String>>,
        /// Set by herdr in responses.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane_id: Option<String>,
    },
    Split {
        direction: SplitDirection,
        ratio: f32,
        first: Box<LayoutNode>,
        second: Box<LayoutNode>,
    },
}

impl LayoutNode {
    /// `(label, pane_id)` of every pane in tree order (responses only carry ids).
    pub fn panes(&self) -> Vec<(Option<&str>, Option<&str>)> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect<'a>(&'a self, out: &mut Vec<(Option<&'a str>, Option<&'a str>)>) {
        match self {
            Self::Pane { label, pane_id, .. } => {
                out.push((label.as_deref(), pane_id.as_deref()))
            }
            Self::Split { first, second, .. } => {
                first.collect(out);
                second.collect(out);
            }
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Pong {
    pub version: String,
    pub protocol: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub workspace_id: String,
    pub label: String,
    pub number: u32,
    pub focused: bool,
    pub active_tab_id: String,
    pub tab_count: u32,
    pub pane_count: u32,
    pub agent_status: AgentStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Tab {
    pub tab_id: String,
    pub workspace_id: String,
    pub label: String,
    pub number: u32,
    pub focused: bool,
    pub pane_count: u32,
    pub agent_status: AgentStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Pane {
    pub pane_id: String,
    pub workspace_id: String,
    pub tab_id: String,
    pub label: Option<String>,
    pub cwd: Option<String>,
    pub focused: bool,
    pub agent: Option<String>,
    pub agent_status: AgentStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Agent {
    /// The name given at `agent start`; `None` for detected, unnamed agents.
    pub name: Option<String>,
    /// The agent kind herdr detected (`opencode`, `claude`, …).
    pub agent: Option<String>,
    pub agent_status: AgentStatus,
    pub pane_id: String,
    pub tab_id: String,
    pub workspace_id: String,
    pub cwd: Option<String>,
    pub interactive_ready: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub version: String,
    pub protocol: u32,
    pub workspaces: Vec<Workspace>,
    pub tabs: Vec<Tab>,
    pub panes: Vec<Pane>,
    pub agents: Vec<Agent>,
    pub focused_workspace_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub argv: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessInfo {
    pub pane_id: String,
    pub shell_pid: Option<u32>,
    pub foreground_process_group_id: Option<u32>,
    pub foreground_processes: Vec<Process>,
}

impl ProcessInfo {
    /// The pane's shell is in the foreground: nothing runs on top of it.
    pub fn at_shell(&self) -> bool {
        self.shell_pid.is_some()
            && self.shell_pid == self.foreground_process_group_id
    }
}

/// What `workspace.create` returns: the workspace, its first tab, and that
/// tab's pane.
#[derive(Debug, Clone, Deserialize)]
pub struct WorkspaceCreated {
    pub workspace: Workspace,
    pub tab: Tab,
    pub root_pane: Pane,
}

/// What `layout.apply` returns.
#[derive(Debug, Clone, Deserialize)]
pub struct Layout {
    pub workspace_id: String,
    pub tab_id: String,
    pub root: LayoutNode,
}

// ---- request params -------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize)]
pub struct WorkspaceCreate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    pub focus: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayoutApply {
    /// The workspace to append a new tab to. herdr refuses `workspace_id`
    /// and `tab_id` together (`invalid_target`): set exactly one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Replaces this tab (its processes end) instead of appending.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_label: Option<String>,
    pub focus: bool,
    pub root: LayoutNode,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentStart {
    pub name: String,
    pub kind: String,
    pub pane_id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// herdr accepts 3001..=300000 ms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    // Recorded from herdr 0.9.5 (protocol 22), 2026-11-21.
    const LAYOUT_APPLY: &str = r#"{"workspace_id":"w1","tab_id":"w1:t2","zoomed":false,"focused_pane_id":"w1:p2","root":{"type":"split","direction":"right","ratio":0.5,"first":{"type":"pane","pane_id":"w1:p2","label":"left","cwd":"/r","command":["sh","-c","echo LEFT-RAN; exec zsh -i"]},"second":{"type":"split","direction":"down","ratio":0.5,"first":{"type":"pane","pane_id":"w1:p3","label":"rt","cwd":"/r","command":["top"]},"second":{"type":"pane","pane_id":"w1:p4","label":"rb","cwd":"/r"}}}}"#;
    const PROCESS_INFO_SHELL: &str = r#"{"foreground_process_group_id":23375,"foreground_processes":[{"argv":["-zsh"],"argv0":"zsh","cmdline":"-zsh","cwd":"/r","name":"zsh","pid":23375}],"pane_id":"w1:p4","shell_pid":23375}"#;
    const AGENT: &str = r#"{"agent":"opencode","agent_status":"idle","cwd":"/r","focused":false,"foreground_cwd":"/r","interactive_ready":true,"name":"coder","pane_id":"w1:p4","revision":1,"state_change_seq":1,"tab_id":"w1:t2","terminal_id":"term_1","terminal_title":"OpenCode","workspace_id":"w1"}"#;

    #[test]
    fn decodes_layout_and_lists_panes_in_order() {
        let layout: Layout = serde_json::from_str(LAYOUT_APPLY).unwrap();
        assert_eq!(layout.tab_id, "w1:t2");
        assert_eq!(
            layout.root.panes(),
            vec![
                (Some("left"), Some("w1:p2")),
                (Some("rt"), Some("w1:p3")),
                (Some("rb"), Some("w1:p4")),
            ]
        );
    }

    #[test]
    fn process_info_at_shell() {
        let info: ProcessInfo = serde_json::from_str(PROCESS_INFO_SHELL).unwrap();
        assert!(info.at_shell());
        let busy: ProcessInfo =
            serde_json::from_str(r#"{"pane_id":"w1:p3","shell_pid":23374}"#)
                .unwrap();
        assert!(!busy.at_shell());
    }

    #[test]
    fn decodes_agent_and_unknown_status() {
        let agent: Agent = serde_json::from_str(AGENT).unwrap();
        assert_eq!(agent.name.as_deref(), Some("coder"));
        assert_eq!(agent.agent_status, AgentStatus::Idle);
        let odd: Agent =
            serde_json::from_str(r#"{"agent_status":"sleeping"}"#).unwrap();
        assert_eq!(odd.agent_status, AgentStatus::Unknown);
    }

    #[test]
    fn layout_request_omits_empty_fields() {
        let node = LayoutNode::Pane {
            label: Some("spec".into()),
            cwd: None,
            env: BTreeMap::new(),
            command: None,
            pane_id: None,
        };
        assert_eq!(
            serde_json::to_string(&node).unwrap(),
            r#"{"type":"pane","label":"spec"}"#
        );
    }
}

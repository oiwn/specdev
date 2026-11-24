//! `.ws.ron`: the herdr workspace a project runs in (`specs/herdr.md`,
//! "Session file").

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

use crate::Error;

pub const FILE: &str = ".ws.ron";

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WsFile {
    /// The herdr session (its own server and socket).
    pub session: String,
    #[serde(default)]
    pub workspace: Option<WorkspaceDef>,
    /// Applies to every pane; a leaf's `env` adds to it.
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
    pub tabs: Vec<TabDef>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceDef {
    #[serde(default)]
    pub label: Option<String>,
    /// Relative to the directory holding `.ws.ron`.
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabDef {
    pub label: String,
    #[serde(default)]
    pub focus: bool,
    pub layout: Node,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Dir {
    Right,
    Down,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub enum Node {
    /// `Split(direction, ratio, first, second)`; `ratio` is the first's share.
    Split(Dir, f32, Box<Node>, Box<Node>),
    /// A command typed into the pane's shell.
    Cmd(String),
    /// An agent started by herdr in the pane (`agent start`).
    Agent {
        name: String,
        kind: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    /// A plain shell.
    Shell,
}

/// What runs in a leaf pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeafKind {
    Cmd(String),
    Agent {
        name: String,
        kind: String,
        args: Vec<String>,
    },
    Shell,
}

impl LeafKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Cmd(_) => "cmd",
            Self::Agent { .. } => "agent",
            Self::Shell => "shell",
        }
    }
}

/// One pane of a tab, with its herdr pane label and full environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaf {
    pub label: String,
    pub kind: LeafKind,
    pub env: BTreeMap<String, String>,
}

impl WsFile {
    /// Read and validate `.ws.ron` from `root`.
    pub fn load(root: &Path) -> Result<Self, Error> {
        let path = root.join(FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::Usage(format!(
                    "no {FILE} in this directory; it describes the herdr workspace (see specs/herdr.md in specdev)"
                )));
            }
            Err(err) => return Err(err.into()),
        };
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, Error> {
        // Optional fields take plain values (`cwd: "."`, not `cwd: Some(".")`).
        let options = ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
        let file: Self = options.from_str(text).map_err(|err| {
            let at = err.span.start;
            Error::Config(format!("{FILE}:{}:{}: {}", at.line, at.col, err.code))
        })?;
        file.validate()
            .map_err(|msg| Error::Config(format!("{FILE}: {msg}")))?;
        Ok(file)
    }

    /// The workspace label: `workspace.label`, else the session name.
    pub fn workspace_label(&self) -> &str {
        self.workspace
            .as_ref()
            .and_then(|w| w.label.as_deref())
            .unwrap_or(&self.session)
    }

    /// The workspace cwd as written, relative to `.ws.ron` (default `.`).
    pub fn workspace_cwd(&self) -> &str {
        self.workspace
            .as_ref()
            .and_then(|w| w.cwd.as_deref())
            .unwrap_or(".")
    }

    /// Agent names in file order.
    pub fn agent_names(&self) -> Vec<String> {
        self.tabs
            .iter()
            .flat_map(|tab| self.leaves(tab))
            .filter_map(|leaf| match leaf.kind {
                LeafKind::Agent { name, .. } => Some(name),
                _ => None,
            })
            .collect()
    }

    /// The leaves of `tab` in tree order (first before second).
    pub fn leaves(&self, tab: &TabDef) -> Vec<Leaf> {
        let mut nodes = Vec::new();
        collect(&tab.layout, &mut nodes);
        let single = nodes.len() == 1;
        nodes
            .into_iter()
            .enumerate()
            .map(|(i, node)| {
                let mut env = self.environment.clone();
                let kind = match node {
                    Node::Cmd(cmd) => LeafKind::Cmd(cmd.clone()),
                    Node::Agent {
                        name,
                        kind,
                        args,
                        env: own,
                    } => {
                        env.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
                        LeafKind::Agent {
                            name: name.clone(),
                            kind: kind.clone(),
                            args: args.clone(),
                        }
                    }
                    Node::Shell | Node::Split(..) => LeafKind::Shell,
                };
                let label = match &kind {
                    LeafKind::Agent { name, .. } => name.clone(),
                    _ if single => tab.label.clone(),
                    _ => format!("{}.{}", tab.label, i + 1),
                };
                Leaf { label, kind, env }
            })
            .collect()
    }

    fn validate(&self) -> Result<(), String> {
        if !valid_session(&self.session) {
            return Err(format!(
                "session `{}` must be letters, digits, `-` or `_`",
                self.session
            ));
        }
        if self.tabs.is_empty() {
            return Err("no tabs".into());
        }
        let focused = self.tabs.iter().filter(|t| t.focus).count();
        if focused > 1 {
            return Err(format!(
                "{focused} tabs have `focus: true`; at most one may"
            ));
        }
        let mut tabs = BTreeSet::new();
        let mut labels = BTreeSet::new();
        for tab in &self.tabs {
            if tab.label.trim().is_empty() {
                return Err("a tab has an empty label".into());
            }
            if !tabs.insert(tab.label.as_str()) {
                return Err(format!("tab `{}` appears twice", tab.label));
            }
            check_node(&tab.label, &tab.layout)?;
            for leaf in self.leaves(tab) {
                if !labels.insert(leaf.label.clone()) {
                    return Err(format!(
                        "pane label `{}` (tab `{}`) is used twice; rename a tab or agent",
                        leaf.label, tab.label
                    ));
                }
            }
        }
        Ok(())
    }
}

fn collect<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    match node {
        Node::Split(_, _, first, second) => {
            collect(first, out);
            collect(second, out);
        }
        leaf => out.push(leaf),
    }
}

fn check_node(tab: &str, node: &Node) -> Result<(), String> {
    match node {
        Node::Split(_, ratio, first, second) => {
            if !(*ratio > 0.0 && *ratio < 1.0) {
                return Err(format!(
                    "tab `{tab}`: split ratio {ratio} must be between 0 and 1"
                ));
            }
            check_node(tab, first)?;
            check_node(tab, second)
        }
        Node::Cmd(cmd) if cmd.trim().is_empty() => {
            Err(format!("tab `{tab}`: empty Cmd"))
        }
        Node::Agent { name, kind, .. } => {
            if !valid_agent_name(name) {
                return Err(format!(
                    "tab `{tab}`: agent name `{name}` must match [a-z][a-z0-9_-]{{0,31}} (herdr's rule)"
                ));
            }
            if kind.trim().is_empty() {
                return Err(format!(
                    "tab `{tab}`: agent `{name}` has an empty kind"
                ));
            }
            Ok(())
        }
        Node::Cmd(_) | Node::Shell => Ok(()),
    }
}

/// herdr's agent name rule: `[a-z][a-z0-9_-]{0,31}`.
fn valid_agent_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && name.len() <= 32
        && chars.all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-'
        })
}

/// A session name becomes a directory under herdr's config dir.
fn valid_session(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The draft format from `specs/herdr.md`.
    const SAMPLE: &str = r#"(
    session: "specdev",
    workspace: (label: "specdev", cwd: "."),
    environment: { "RUST_LOG": "info", "EDITOR": "hx" },
    tabs: [
        (label: "spec", layout: Cmd("specdev tui")),
        (label: "crew", focus: true, layout: Split(Right, 0.5,
            Agent(name: "orch", kind: "claude"),
            Split(Down, 0.5,
                Agent(name: "coder", kind: "opencode", env: { "SPECDEV_SESSION": "coder" }),
                Agent(name: "tester", kind: "opencode", args: ["-m", "x"]),
            ),
        )),
        (label: "cmd", layout: Split(Down, 0.7, Shell, Cmd("eza --long"))),
    ],
)"#;

    fn err(text: &str) -> String {
        WsFile::parse(text).unwrap_err().to_string()
    }

    #[test]
    fn parses_the_draft_format() {
        let file = WsFile::parse(SAMPLE).unwrap();
        assert_eq!(file.session, "specdev");
        assert_eq!(file.workspace_label(), "specdev");
        assert_eq!(file.tabs.len(), 3);
        assert!(file.tabs[1].focus);
    }

    #[test]
    fn leaves_are_labelled_in_tree_order() {
        let file = WsFile::parse(SAMPLE).unwrap();
        let labels = |i: usize| -> Vec<String> {
            file.leaves(&file.tabs[i])
                .into_iter()
                .map(|l| l.label)
                .collect()
        };
        assert_eq!(labels(0), ["spec"]);
        assert_eq!(labels(1), ["orch", "coder", "tester"]);
        assert_eq!(labels(2), ["cmd.1", "cmd.2"]);
    }

    #[test]
    fn leaf_env_extends_the_environment() {
        let file = WsFile::parse(SAMPLE).unwrap();
        let crew = file.leaves(&file.tabs[1]);
        let coder = &crew[1];
        assert_eq!(coder.env["SPECDEV_SESSION"], "coder");
        assert_eq!(coder.env["RUST_LOG"], "info");
        assert!(!crew[0].env.contains_key("SPECDEV_SESSION"));
        assert_eq!(
            crew[2].kind,
            LeafKind::Agent {
                name: "tester".into(),
                kind: "opencode".into(),
                args: vec!["-m".into(), "x".into()],
            }
        );
    }

    #[test]
    fn defaults_without_a_workspace_block() {
        let file =
            WsFile::parse(r#"(session: "s", tabs: [(label: "a", layout: Shell)])"#)
                .unwrap();
        assert_eq!(file.workspace_label(), "s");
        assert_eq!(file.workspace, None);
    }

    #[test]
    fn syntax_errors_carry_a_position() {
        let msg = err("(\n  session: \"s\",\n  tabs: [ oops ],\n)");
        assert!(msg.starts_with(".ws.ron:3:"), "{msg}");
    }

    #[test]
    fn the_old_rmux_format_is_rejected() {
        let msg = err(r#"(session: "s", windows: [(name: "a", commands: ["x"])])"#);
        assert!(msg.contains("windows"), "{msg}");
    }

    #[test]
    fn validation_rules() {
        let tab = |layout: &str| {
            format!(r#"(session: "s", tabs: [(label: "a", layout: {layout})])"#)
        };
        assert!(err(&tab("Split(Right, 1.0, Shell, Shell)")).contains("ratio"));
        assert!(
            err(&tab(r#"Agent(name: "Coder", kind: "x")"#)).contains("must match")
        );
        assert!(err(&tab(r#"Agent(name: "c", kind: "")"#)).contains("empty kind"));
        assert!(
            err(&tab(r#"Split(Down, 0.5, Agent(name: "c", kind: "x"), Agent(name: "c", kind: "x"))"#))
                .contains("used twice")
        );
        assert!(err(r#"(session: "s", tabs: [])"#).contains("no tabs"));
        assert!(
            err(r#"(session: "a b", tabs: [(label: "a", layout: Shell)])"#)
                .contains("session")
        );
        assert!(
            err(r#"(session: "s", tabs: [(label: "a", layout: Shell), (label: "a", layout: Shell)])"#)
                .contains("twice")
        );
        assert!(
            err(r#"(session: "s", tabs: [(label: "a", focus: true, layout: Shell), (label: "b", focus: true, layout: Shell)])"#)
                .contains("focus")
        );
    }
}

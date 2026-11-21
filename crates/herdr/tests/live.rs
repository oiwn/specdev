//! Against a real herdr (0.9.5, protocol 22). Ignored by default:
//! `cargo test -p specdev-herdr -- --ignored`. Uses its own session,
//! `specdev-test`, and removes it at the end.

use std::collections::BTreeMap;
use std::process::Command;
use std::time::Duration;

use specdev_herdr::{
    Client, LayoutApply, LayoutNode, SplitDirection, Target, WorkspaceCreate,
    start_server,
};

const SESSION: &str = "specdev-test";

/// Stops and deletes the session even when an assertion fails.
struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        for args in [["session", "stop", SESSION], ["session", "delete", SESSION]] {
            let _ = Command::new("herdr").args(args).output();
        }
    }
}

fn pane(label: &str) -> LayoutNode {
    LayoutNode::Pane {
        label: Some(label.into()),
        cwd: None,
        env: BTreeMap::from([("SPECDEV_LIVE".into(), label.into())]),
        command: None,
        pane_id: None,
    }
}

#[test]
#[ignore = "needs herdr 0.9.5 installed"]
fn builds_a_tab_and_types_into_it() {
    let _cleanup = Cleanup;
    let pong =
        start_server(SESSION, Duration::from_secs(15)).expect("server starts");
    assert_eq!(pong.protocol, specdev_herdr::PROTOCOL);

    let client = Client::new(&Target::Session(Some(SESSION.into())));
    let created = client
        .workspace_create(&WorkspaceCreate {
            label: Some("live".into()),
            cwd: Some(std::env::temp_dir().to_string_lossy().into_owned()),
            ..WorkspaceCreate::default()
        })
        .unwrap();

    let layout = client
        .layout_apply(&LayoutApply {
            workspace_id: None,
            tab_id: Some(created.tab.tab_id.clone()),
            tab_label: Some("crew".into()),
            focus: false,
            root: LayoutNode::Split {
                direction: SplitDirection::Right,
                ratio: 0.5,
                first: Box::new(pane("left")),
                second: Box::new(pane("right")),
            },
        })
        .unwrap();
    let panes = layout.root.panes();
    assert_eq!(panes.len(), 2);
    let right = panes[1].1.expect("pane id").to_owned();

    // The first tab was replaced, not kept beside the new one.
    let tabs = client
        .tab_list(Some(&created.workspace.workspace_id))
        .unwrap();
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].label, "crew");

    // A fresh pane sits at its shell; typed input runs there with the env.
    std::thread::sleep(Duration::from_millis(500));
    assert!(client.pane_process_info(&right).unwrap().at_shell());
    client
        .pane_send_input(&right, "echo LIVE=$SPECDEV_LIVE", &["enter"])
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let text = client.pane_read(&right, 10).unwrap();
    assert!(text.contains("LIVE=right"), "pane text: {text}");

    let snapshot = client.session_snapshot().unwrap();
    assert!(
        snapshot
            .panes
            .iter()
            .any(|p| p.label.as_deref() == Some("left"))
    );

    client
        .workspace_close(&created.workspace.workspace_id)
        .unwrap();
    assert!(client.workspace_list().unwrap().is_empty());
}

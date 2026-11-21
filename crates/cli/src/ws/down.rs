//! `specdev ws down`: close the workspace with one `workspace.close`, which
//! ends every pane and its processes, agents included. The session server
//! keeps running, so the next `up` builds fresh instead of finding a
//! restored layout of bare shells.

use serde::Serialize;
use specdev_herdr::Client;

use super::config::WsFile;
use crate::Error;
use crate::output::{self, Format, Report};

#[derive(Debug, Serialize)]
pub struct DownReport {
    pub session: String,
    pub workspace: String,
    /// The closed workspace's id; `None` when there was nothing to close.
    pub closed: Option<String>,
    /// Whether the session's server was running.
    pub running: bool,
}

impl Report for DownReport {
    fn text(&self) -> String {
        match (&self.closed, self.running) {
            (Some(id), _) => format!(
                "closed workspace {} ({id}); herdr session {} keeps running (`herdr session stop {}` stops it)",
                self.workspace, self.session, self.session
            ),
            (None, true) => format!(
                "no workspace {} in session {}; nothing to close",
                self.workspace, self.session
            ),
            (None, false) => format!(
                "herdr session {} is stopped; nothing to close",
                self.session
            ),
        }
    }
}

pub fn run(file: &WsFile, client: &Client, format: Format) -> Result<(), Error> {
    let mut report = DownReport {
        session: file.session.clone(),
        workspace: file.workspace_label().to_owned(),
        closed: None,
        running: true,
    };
    match client.connect() {
        Ok(_) => {}
        Err(specdev_herdr::Error::ServerNotRunning { .. }) => {
            report.running = false;
            return output::emit(&report, format);
        }
        Err(err) => return Err(err.into()),
    }
    let workspace = client
        .workspace_list()?
        .into_iter()
        .find(|w| w.label == report.workspace);
    if let Some(ws) = workspace {
        client.workspace_close(&ws.workspace_id)?;
        report.closed = Some(ws.workspace_id);
    }
    output::emit(&report, format)
}

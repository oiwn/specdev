//! `specdev ws`: the herdr workspace described by `.ws.ron`
//! (`specs/herdr.md`). Behind the default `herdr` cargo feature.

mod config;
mod down;
mod progress;
mod status;
#[cfg(test)]
mod test_herdr;
mod up;

use std::path::Path;

use clap::Subcommand;
use specdev_herdr::{Client, Target};

use crate::Error;
use crate::output::{self, Format};
use config::WsFile;
use status::WsStatus;

#[derive(Subcommand, Debug, PartialEq)]
pub enum WsCommands {
    /// Build the workspace and attach
    ///
    /// Starts the herdr session if it is stopped, builds the workspace from
    /// .ws.ron, and attaches; when it is already up it only attaches.
    Up {
        /// Build without attaching this terminal to the session
        #[arg(long)]
        no_attach: bool,
    },
    /// Stop the crew, close the workspace, and quit herdr when it holds nothing else
    Down,
    /// The workspace in .ws.ron next to what the herdr session holds
    Status,
}

pub fn run(command: WsCommands, format: Format) -> Result<(), Error> {
    let root = Path::new("");
    let file = WsFile::load(root)?;
    let client = client(&file);
    match command {
        WsCommands::Up { no_attach } => {
            up::run(&file, root, &client, no_attach, format)
        }
        WsCommands::Down => down::run(&file, &client, format),
        WsCommands::Status => status(&file, &client, format),
    }
}

/// A client for the session `.ws.ron` names, whatever `HERDR_SESSION` says:
/// `ws` may run inside a pane of another session.
fn client(file: &WsFile) -> Client {
    Client::new(&Target::Session(Some(file.session.clone())))
}

fn status(file: &WsFile, client: &Client, format: Format) -> Result<(), Error> {
    let snapshot = match client.connect() {
        Ok(_) => Some(client.session_snapshot()?),
        Err(specdev_herdr::Error::ServerNotRunning { .. }) => None,
        Err(err) => return Err(err.into()),
    };
    output::emit(&WsStatus::build(file, snapshot.as_ref()), format)
}

impl From<specdev_herdr::Error> for Error {
    fn from(err: specdev_herdr::Error) -> Self {
        Error::Herdr(err.to_string())
    }
}

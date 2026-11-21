//! Starting a named session's server. API calls never start one (they fail
//! with `server_not_running`), and `herdr --session <name> server` stays in
//! the foreground, so it is spawned detached here.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::client::Client;
use crate::error::{Error, Result};
use crate::socket::Target;
use crate::types::Pong;

const POLL: Duration = Duration::from_millis(50);

/// The `herdr` binary: `SPECDEV_HERDR_BIN` when set, else `herdr` on PATH.
pub fn herdr_binary() -> OsString {
    std::env::var_os("SPECDEV_HERDR_BIN")
        .filter(|bin| !bin.is_empty())
        .unwrap_or_else(|| OsString::from("herdr"))
}

/// Start the server of session `name` in the background and wait until it
/// answers `ping` (protocol checked), or `deadline` passes.
pub fn start_server(name: &str, deadline: Duration) -> Result<Pong> {
    let bin = herdr_binary();
    let mut child = Command::new(&bin)
        .args(["--session", name, "server"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Its own process group: Ctrl-C in the caller's terminal doesn't reach it.
        .process_group(0)
        .spawn()
        .map_err(|err| {
            let bin = bin.to_string_lossy();
            match err.kind() {
                std::io::ErrorKind::NotFound => Error::Spawn(format!(
                    "`{bin}` not found; install herdr (https://herdr.dev) or set SPECDEV_HERDR_BIN"
                )),
                _ => Error::Spawn(format!("starting `{bin}`: {err}")),
            }
        })?;

    let client = Client::new(&Target::Session(Some(name.to_owned())));
    let until = Instant::now() + deadline;
    loop {
        match client.connect() {
            Ok(pong) => return Ok(pong),
            Err(Error::ServerNotRunning { .. }) => {}
            Err(err) => return Err(err),
        }
        if let Some(status) = child.try_wait()? {
            return Err(Error::Spawn(format!(
                "herdr session {name} exited at startup ({status})"
            )));
        }
        if Instant::now() >= until {
            return Err(Error::Spawn(format!(
                "herdr session {name} did not answer within {} s",
                deadline.as_secs()
            )));
        }
        std::thread::sleep(POLL);
    }
}

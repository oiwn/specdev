//! Stopping and deleting named sessions through herdr's own CLI. The socket
//! API has `server.stop`, but no method to delete a stopped session's saved
//! state; `herdr session stop <name>` also waits until the session's sockets
//! are gone, which a raw `server.stop` call does not.

use std::ffi::OsStr;
use std::process::Command;

use crate::error::{Error, Result};
use crate::server::herdr_binary;

/// Stop a named session: the server shuts down, its panes and their
/// processes are ended, and its saved layout stays in the session directory.
pub fn stop_session(name: &str) -> Result<()> {
    run(herdr_binary().as_os_str(), "stop", name)
}

/// Delete a stopped named session: its directory (saved layout and history)
/// is removed, so starting the session again restores nothing.
pub fn delete_session(name: &str) -> Result<()> {
    run(herdr_binary().as_os_str(), "delete", name)
}

fn run(bin: &OsStr, action: &str, name: &str) -> Result<()> {
    let output = Command::new(bin)
        .args(["session", action, name])
        .output()
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => Error::Spawn(format!(
                "`{}` not found; install herdr (https://herdr.dev) or set SPECDEV_HERDR_BIN",
                bin.to_string_lossy()
            )),
            _ => Error::Spawn(format!(
                "running `{} session {action} {name}`: {err}",
                bin.to_string_lossy()
            )),
        })?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        format!("exited with {}", output.status)
    };
    Err(Error::Herdr {
        code: format!("session_{action}_failed"),
        message: format!("herdr session {action} {name}: {detail}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn runs_the_cli_and_reports_failure() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-herdr");
        let log = dir.path().join("args");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"$@\" >> {}\nif [ \"$2\" = delete ]; then echo 'session s is running; stop it before deleting' >&2; exit 1; fi\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))
            .unwrap();

        run(bin.as_os_str(), "stop", "s").unwrap();
        let err = run(bin.as_os_str(), "delete", "s").unwrap_err();
        assert!(err.is("session_delete_failed"), "{err:?}");
        assert!(err.to_string().contains("stop it before deleting"), "{err}");
        let args = std::fs::read_to_string(&log).unwrap();
        assert_eq!(args, "session stop s\nsession delete s\n");
    }
}

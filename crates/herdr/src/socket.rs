//! Where a herdr session's API socket lives, resolved the way herdr does
//! (`src/session.rs` and `src/config/io.rs` upstream).

use std::ffi::OsString;
use std::path::PathBuf;

const SOCKET_FILE: &str = "herdr.sock";

/// Which herdr server to talk to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A session by name; `None` is the default session.
    Session(Option<String>),
    /// An explicit socket path.
    Path(PathBuf),
}

impl Target {
    /// The target herdr itself would pick: an explicit session name first,
    /// then `HERDR_SOCKET_PATH`, then `HERDR_SESSION`, then the default.
    pub fn resolve(session: Option<&str>) -> Self {
        resolve_with(session, |key| std::env::var_os(key))
    }

    /// The socket path for this target.
    pub fn socket_path(&self) -> PathBuf {
        socket_path_with(self, |key| std::env::var_os(key))
    }
}

fn resolve_with(
    session: Option<&str>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Target {
    if let Some(name) = session {
        return Target::Session(Some(name.to_owned()));
    }
    if let Some(path) = env("HERDR_SOCKET_PATH").filter(|p| !p.is_empty()) {
        return Target::Path(PathBuf::from(path));
    }
    let name = env("HERDR_SESSION")
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string_lossy().into_owned());
    Target::Session(name)
}

fn socket_path_with(
    target: &Target,
    env: impl Fn(&str) -> Option<OsString>,
) -> PathBuf {
    match target {
        Target::Path(path) => path.clone(),
        Target::Session(None) => config_dir(&env).join(SOCKET_FILE),
        Target::Session(Some(name)) => config_dir(&env)
            .join("sessions")
            .join(name)
            .join(SOCKET_FILE),
    }
}

/// `$XDG_CONFIG_HOME/herdr`, else `$HOME/.config/herdr`.
fn config_dir(env: &impl Fn(&str) -> Option<OsString>) -> PathBuf {
    if let Some(dir) = env("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir).join("herdr");
    }
    let home = env("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".config").join("herdr")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(
        vars: &'a [(&'a str, &'a str)],
    ) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |key| {
            vars.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn explicit_session_beats_environment() {
        let vars = [("HERDR_SOCKET_PATH", "/x.sock"), ("HERDR_SESSION", "other")];
        assert_eq!(
            resolve_with(Some("specdev"), env(&vars)),
            Target::Session(Some("specdev".into()))
        );
    }

    #[test]
    fn socket_path_env_beats_session_env() {
        let vars = [("HERDR_SOCKET_PATH", "/x.sock"), ("HERDR_SESSION", "other")];
        assert_eq!(
            resolve_with(None, env(&vars)),
            Target::Path("/x.sock".into())
        );
    }

    #[test]
    fn session_env_then_default() {
        let vars = [("HERDR_SESSION", "other")];
        assert_eq!(
            resolve_with(None, env(&vars)),
            Target::Session(Some("other".into()))
        );
        assert_eq!(resolve_with(None, env(&[])), Target::Session(None));
    }

    #[test]
    fn paths_follow_xdg_then_home() {
        let home = [("HOME", "/home/u")];
        assert_eq!(
            socket_path_with(&Target::Session(None), env(&home)),
            PathBuf::from("/home/u/.config/herdr/herdr.sock")
        );
        let xdg = [("HOME", "/home/u"), ("XDG_CONFIG_HOME", "/cfg")];
        assert_eq!(
            socket_path_with(&Target::Session(Some("s".into())), env(&xdg)),
            PathBuf::from("/cfg/herdr/sessions/s/herdr.sock")
        );
    }
}

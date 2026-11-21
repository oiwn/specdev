//! The transport: one Unix-socket connection per request, one JSON line
//! each way (herdr's own `ApiClient` does the same; the server closes the
//! connection after answering).

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::socket::Target;
use crate::types::{
    Agent, AgentStart, AgentStatus, Layout, LayoutApply, Pane, Pong, ProcessInfo,
    Snapshot, Tab, Workspace, WorkspaceCreate, WorkspaceCreated,
};

/// The herdr socket protocol this client speaks (herdr 0.9.5).
pub const PROTOCOL: u32 = 22;

/// Enough for any quick call; waits pass their own, longer timeout.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// Extra time on top of a server-side wait, so the server answers first.
const WAIT_SLACK: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct Client {
    socket: PathBuf,
    timeout: Duration,
}

impl Client {
    /// A client for `target`. No connection is made until the first call.
    pub fn new(target: &Target) -> Self {
        Self::at(target.socket_path())
    }

    /// A client for an explicit socket path.
    pub fn at(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            timeout: DEFAULT_TIMEOUT,
        }
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// The same client with another read and write timeout.
    pub fn with_timeout(self, timeout: Duration) -> Self {
        Self { timeout, ..self }
    }

    /// Ping and check the protocol version.
    pub fn connect(&self) -> Result<Pong> {
        let pong = self.ping()?;
        if pong.protocol != PROTOCOL {
            return Err(Error::Protocol {
                expected: PROTOCOL,
                got: pong.protocol,
                version: pong.version,
            });
        }
        Ok(pong)
    }

    /// One request, one answer: the `result` object, or the error body.
    pub fn call<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<R> {
        self.call_with_timeout(method, params, self.timeout)
    }

    fn call_with_timeout<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
        timeout: Duration,
    ) -> Result<R> {
        let mut stream =
            UnixStream::connect(&self.socket).map_err(|err| match err.kind() {
                ErrorKind::NotFound | ErrorKind::ConnectionRefused => {
                    Error::ServerNotRunning {
                        socket: self.socket.clone(),
                    }
                }
                _ => Error::Io(err),
            })?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;

        let request = json!({
            "id": format!("specdev:{method}"),
            "method": method,
            "params": params,
        });
        let mut line = serde_json::to_vec(&request)
            .map_err(|e| Error::Decode(e.to_string()))?;
        line.push(b'\n');
        stream.write_all(&line)?;

        let mut answer = String::new();
        BufReader::new(stream).read_line(&mut answer)?;
        if answer.trim().is_empty() {
            return Err(Error::Decode(format!("empty answer to {method}")));
        }
        decode(&answer)
    }

    /// A call whose result wraps its payload in one named field
    /// (`{"type": "pane_list", "panes": [...]}` → the panes).
    fn field<P: Serialize, T: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
        timeout: Duration,
    ) -> Result<T> {
        let mut result: serde_json::Map<String, Value> =
            self.call_with_timeout(method, params, timeout)?;
        result.remove("type");
        let mut fields = result.into_iter();
        match (fields.next(), fields.next()) {
            (Some((_, value)), None) => serde_json::from_value(value)
                .map_err(|e| Error::Decode(e.to_string())),
            _ => Err(Error::Decode(format!(
                "{method}: expected one result field"
            ))),
        }
    }

    fn ok<P: Serialize>(&self, method: &str, params: &P) -> Result<()> {
        self.call::<_, Value>(method, params).map(drop)
    }

    pub fn ping(&self) -> Result<Pong> {
        self.call("ping", &json!({}))
    }

    pub fn session_snapshot(&self) -> Result<Snapshot> {
        self.field("session.snapshot", &json!({}), self.timeout)
    }

    pub fn workspace_create(
        &self,
        params: &WorkspaceCreate,
    ) -> Result<WorkspaceCreated> {
        self.call("workspace.create", params)
    }

    pub fn workspace_list(&self) -> Result<Vec<Workspace>> {
        self.field("workspace.list", &json!({}), self.timeout)
    }

    pub fn workspace_focus(&self, workspace_id: &str) -> Result<()> {
        self.ok("workspace.focus", &json!({ "workspace_id": workspace_id }))
    }

    /// Closes the workspace: every pane closes and its processes end.
    pub fn workspace_close(&self, workspace_id: &str) -> Result<()> {
        self.ok("workspace.close", &json!({ "workspace_id": workspace_id }))
    }

    pub fn tab_list(&self, workspace_id: Option<&str>) -> Result<Vec<Tab>> {
        self.field(
            "tab.list",
            &json!({ "workspace_id": workspace_id }),
            self.timeout,
        )
    }

    pub fn tab_focus(&self, tab_id: &str) -> Result<()> {
        self.ok("tab.focus", &json!({ "tab_id": tab_id }))
    }

    pub fn layout_apply(&self, params: &LayoutApply) -> Result<Layout> {
        self.field("layout.apply", params, self.timeout)
    }

    pub fn pane_list(&self, workspace_id: Option<&str>) -> Result<Vec<Pane>> {
        self.field(
            "pane.list",
            &json!({ "workspace_id": workspace_id }),
            self.timeout,
        )
    }

    pub fn pane_get(&self, pane_id: &str) -> Result<Pane> {
        self.field("pane.get", &json!({ "pane_id": pane_id }), self.timeout)
    }

    pub fn pane_process_info(&self, pane_id: &str) -> Result<ProcessInfo> {
        self.field(
            "pane.process_info",
            &json!({ "pane_id": pane_id }),
            self.timeout,
        )
    }

    /// Types `text` into the pane, then presses `keys` (e.g. `["enter"]`).
    pub fn pane_send_input(
        &self,
        pane_id: &str,
        text: &str,
        keys: &[&str],
    ) -> Result<()> {
        self.ok(
            "pane.send_input",
            &json!({ "pane_id": pane_id, "text": text, "keys": keys }),
        )
    }

    /// The last `lines` lines of a pane's screen text.
    pub fn pane_read(&self, pane_id: &str, lines: u32) -> Result<String> {
        #[derive(serde::Deserialize)]
        struct Read {
            #[serde(default)]
            text: String,
        }
        let read: Read = self.field(
            "pane.read",
            &json!({ "pane_id": pane_id, "source": "recent", "lines": lines }),
            self.timeout,
        )?;
        Ok(read.text)
    }

    pub fn agent_list(&self) -> Result<Vec<Agent>> {
        self.field("agent.list", &json!({}), self.timeout)
    }

    pub fn agent_get(&self, target: &str) -> Result<Agent> {
        self.field("agent.get", &json!({ "target": target }), self.timeout)
    }

    /// Starts an agent in a pane at its shell prompt; returns once herdr
    /// sees it ready (or `timeout_ms` passes).
    pub fn agent_start(&self, params: &AgentStart) -> Result<Agent> {
        let wait =
            Duration::from_millis(params.timeout_ms.unwrap_or(30_000)) + WAIT_SLACK;
        let mut result: serde_json::Map<String, Value> =
            self.call_with_timeout("agent.start", params, wait)?;
        let agent = result.remove("agent").ok_or_else(|| {
            Error::Decode("agent.start: no agent in the answer".into())
        })?;
        serde_json::from_value(agent).map_err(|e| Error::Decode(e.to_string()))
    }

    pub fn agent_send_keys(&self, target: &str, keys: &[&str]) -> Result<()> {
        self.ok(
            "agent.send_keys",
            &json!({ "target": target, "keys": keys }),
        )
    }

    /// Waits until the agent reaches one of `until`; a `timeout` herdr error
    /// when it doesn't within `timeout`.
    pub fn agent_wait(
        &self,
        target: &str,
        until: &[AgentStatus],
        timeout: Duration,
    ) -> Result<()> {
        let params = json!({
            "target": target,
            "until": until,
            "timeout_ms": u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
        });
        self.call_with_timeout::<_, Value>(
            "agent.wait",
            &params,
            timeout + WAIT_SLACK,
        )
        .map(drop)
    }
}

/// Turn one answer line into the `result` or the herdr error.
fn decode<R: DeserializeOwned>(line: &str) -> Result<R> {
    let value: Value =
        serde_json::from_str(line).map_err(|e| Error::Decode(e.to_string()))?;
    if let Some(error) = value.get("error") {
        return Err(Error::Herdr {
            code: string_at(error, "code"),
            message: string_at(error, "message"),
        });
    }
    let result = value.get("result").cloned().ok_or_else(|| {
        Error::Decode(format!("no result or error in {line:.200}"))
    })?;
    serde_json::from_value(result).map_err(|e| Error::Decode(e.to_string()))
}

fn string_at(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::thread;

    use super::*;

    // Recorded from herdr 0.9.5 (protocol 22), 2026-11-21.
    const PONG: &str = r#"{"id":"1","result":{"type":"pong","version":"0.9.5","protocol":22,"capabilities":{"live_handoff":true,"detached_server_daemon":false}}}"#;
    const NAME_TAKEN: &str = r#"{"error":{"code":"agent_name_taken","message":"agent name coder is already used"},"id":"cli:agent:start"}"#;

    /// A fake herdr: answers each connection with the next canned line and
    /// hands back the request lines it received.
    fn fake(
        answers: Vec<&'static str>,
    ) -> (tempfile::TempDir, Client, thread::JoinHandle<Vec<String>>) {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("herdr.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let server = thread::spawn(move || {
            let mut seen = Vec::new();
            for answer in answers {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                seen.push(line);
                let mut stream = reader.into_inner();
                writeln!(stream, "{answer}").unwrap();
            }
            seen
        });
        (dir, Client::at(socket), server)
    }

    #[test]
    fn connect_checks_protocol() {
        let (_dir, client, server) = fake(vec![PONG]);
        let pong = client.connect().unwrap();
        assert_eq!(pong.version, "0.9.5");
        let seen = server.join().unwrap();
        let request: Value = serde_json::from_str(&seen[0]).unwrap();
        assert_eq!(request["method"], "ping");
        assert!(request["params"].is_object());
        assert!(seen[0].ends_with('\n'));
    }

    #[test]
    fn other_protocol_is_refused() {
        let (_dir, client, server) = fake(vec![
            r#"{"id":"1","result":{"type":"pong","version":"1.0.0","protocol":23}}"#,
        ]);
        let err = client.connect().unwrap_err();
        server.join().unwrap();
        assert!(
            matches!(
                err,
                Error::Protocol {
                    got: 23,
                    expected: 22,
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(err.to_string().contains("protocol 23"), "{err}");
    }

    #[test]
    fn herdr_errors_keep_their_code() {
        let (_dir, client, server) = fake(vec![NAME_TAKEN]);
        let err = client
            .agent_start(&AgentStart {
                name: "coder".into(),
                kind: "opencode".into(),
                pane_id: "w1:p2".into(),
                args: vec![],
                timeout_ms: Some(4000),
            })
            .unwrap_err();
        let seen = server.join().unwrap();
        assert!(err.is(crate::error::code::AGENT_NAME_TAKEN), "{err:?}");
        let request: Value = serde_json::from_str(&seen[0]).unwrap();
        assert_eq!(request["method"], "agent.start");
        assert_eq!(request["params"]["timeout_ms"], 4000);
        assert!(request["params"].get("args").is_none());
    }

    #[test]
    fn single_field_results_are_unwrapped() {
        let (_dir, client, server) = fake(vec![
            r#"{"id":"3","result":{"type":"workspace_list","workspaces":[{"workspace_id":"w1","label":"specdev","number":1}]}}"#,
            r#"{"id":"x","result":{"type":"ok"}}"#,
        ]);
        let workspaces = client.workspace_list().unwrap();
        assert_eq!(workspaces[0].label, "specdev");
        client.workspace_close("w1").unwrap();
        let seen = server.join().unwrap();
        let close: Value = serde_json::from_str(&seen[1]).unwrap();
        assert_eq!(close["params"]["workspace_id"], "w1");
    }

    #[test]
    fn missing_socket_means_server_not_running() {
        let dir = tempfile::tempdir().unwrap();
        let err = Client::at(dir.path().join("none.sock")).ping().unwrap_err();
        assert!(err.is(crate::error::code::SERVER_NOT_RUNNING), "{err:?}");
    }

    #[test]
    fn garbage_answer_is_a_decode_error() {
        let (_dir, client, server) = fake(vec!["not json"]);
        let err = client.ping().unwrap_err();
        server.join().unwrap();
        assert!(matches!(err, Error::Decode(_)), "{err:?}");
    }
}

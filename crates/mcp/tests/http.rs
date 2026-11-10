//! Model-free executable/HTTP checks. No model preparation or downloads.
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Service {
    child: Child,
    port: u16,
}

impl Service {
    fn start() -> Self {
        Self::start_with_home(
            &std::env::temp_dir()
                .join(format!("specdev-empty-home-{}", std::process::id())),
        )
    }

    /// `specdev_home` holds the trust file the server reads.
    fn start_with_home(specdev_home: &std::path::Path) -> Self {
        let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reservation.local_addr().unwrap().port();
        drop(reservation);
        let child = Command::new(env!("CARGO_BIN_EXE_specdev-mcp"))
            .env("SPECDEV_HOME", specdev_home)
            .env("SPECDEV_MCP_PORT", port.to_string())
            .env("SPECDEV_MCP_DEVICE", "cpu")
            .env("SPECDEV_MCP_PRELOAD", "0")
            .env(
                "HF_HOME",
                std::env::temp_dir().join(format!(
                    "specdev-empty-model-cache-{}-{port}",
                    std::process::id()
                )),
            )
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut service = Self { child, port };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            assert!(
                service.child.try_wait().unwrap().is_none(),
                "server exited at startup"
            );
            assert!(Instant::now() < deadline, "startup timeout");
            std::thread::sleep(Duration::from_millis(10));
        }
        service
    }

    fn call(&self, method: &str, arguments: Value) -> (u16, Value) {
        self.call_with_headers(method, arguments, "")
    }

    /// `extra` is raw header lines, each ending in `\r\n`.
    fn call_with_headers(
        &self,
        method: &str,
        arguments: Value,
        extra: &str,
    ) -> (u16, Value) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut params = json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {}}});
        params
            .as_object_mut()
            .unwrap()
            .extend(arguments.as_object().unwrap().clone());
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .map(|name| format!("Mcp-Name: {name}\r\n"))
            .unwrap_or_default();
        let body =
            json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params})
                .to_string();
        write!(stream, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nMCP-Protocol-Version: 2026-07-28\r\nMcp-Method: {method}\r\n{name}{extra}Content-Length: {}\r\n\r\n{body}", self.port, body.len()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        let status = headers.split_whitespace().nth(1).unwrap().parse().unwrap();
        (status, serde_json::from_str(body).unwrap_or(Value::Null))
    }

    /// A legacy-era request: no `_meta`, protocol only in the HTTP header.
    fn call_legacy(
        &self,
        method: &str,
        params: Value,
        version: &str,
        extra: &str,
    ) -> (u16, Value) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let body =
            json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params})
                .to_string();
        write!(stream, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nMCP-Protocol-Version: {version}\r\n{extra}Content-Length: {}\r\n\r\n{body}", self.port, body.len()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        let status = headers.split_whitespace().nth(1).unwrap().parse().unwrap();
        (status, serde_json::from_str(body).unwrap_or(Value::Null))
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn local_discovery_and_two_clients_without_weights() {
    let service = Service::start();
    let (status, tools) = service.call("tools/list", json!({}));
    assert_eq!(status, 200);
    let tools = tools["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert!(tools.iter().any(|tool| tool["name"] == "decide"));
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let service = &service;
            scope.spawn(move || {
                let (status, response) = service.call(
                    "tools/call",
                    json!({"name":"server_status", "arguments":{}}),
                );
                assert_eq!(status, 200);
                assert_eq!(response["result"]["isError"], false);
                let state: Value = serde_json::from_str(
                    response["result"]["content"][0]["text"].as_str().unwrap(),
                )
                .unwrap();
                assert_eq!(state["model"], "absent");
            });
        }
    });
    let (_, invalid) = service.call(
        "tools/call",
        json!({"name":"decide", "arguments":{"state":"context", "questions":{}}}),
    );
    assert_eq!(invalid["result"]["isError"], true);
    // A new connection after the failed tool call remains usable.
    let (_, missing) = service.call("tools/call", json!({"name":"decide","arguments":{"state":"context","questions":{"q":{"type":"boolean","instructions":"ready?"}}}}));
    assert_eq!(missing["result"]["isError"], true);
    assert!(
        missing["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("model absent")
    );
    assert_eq!(service.call("tools/list", json!({})).0, 200);
    assert!(
        Command::new("kill")
            .args(["-TERM", &service.child.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let mut service = service;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = service.child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(Instant::now() < deadline, "graceful shutdown timeout");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn project_comes_from_header_and_trust_file() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path().join("proj");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(
        home.join("trusted.toml"),
        format!(
            "[[root]]\npath = \"{}\"\nadded = \"2026-11-10\"\n",
            root.display()
        ),
    )
    .unwrap();
    let service = Service::start_with_home(&home);
    let status = |extra: &str| -> Value {
        let (code, response) = service.call_with_headers(
            "tools/call",
            json!({"name":"server_status", "arguments":{}}),
            extra,
        );
        assert_eq!(code, 200);
        assert_eq!(response["result"]["isError"], false);
        serde_json::from_str(
            response["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .unwrap()
    };

    let resolved = status(&format!("X-Specdev-Root: {}/src\r\n", root.display()));
    assert_eq!(resolved["project"]["name"], "proj");
    assert_eq!(resolved["project"]["root"], root.display().to_string());
    assert!(resolved["project_error"].is_null());

    let missing = status("");
    assert!(missing["project"].is_null());
    assert!(
        missing["project_error"]
            .as_str()
            .unwrap()
            .starts_with("missing X-Specdev-Root")
    );

    let other = tmp.path().join("other");
    let untrusted = status(&format!("X-Specdev-Root: {}\r\n", other.display()));
    assert!(
        untrusted["project_error"]
            .as_str()
            .unwrap()
            .contains("run `specdev init` in")
    );
}

#[test]
fn legacy_clients_initialize_and_call_tools() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path().join("proj");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(
        tmp.path().join("trusted.toml"),
        format!("[[root]]\npath = \"{}\"\n", root.display()),
    )
    .unwrap();
    let service = Service::start_with_home(tmp.path());
    for version in ["2025-03-26", "2025-06-18", "2025-11-25"] {
        let (code, init) = service.call_legacy(
            "initialize",
            json!({"protocolVersion": version, "capabilities": {}, "clientInfo": {"name": "probe", "version": "0"}}),
            version,
            "",
        );
        assert_eq!(code, 200);
        assert_eq!(init["result"]["protocolVersion"], version);
    }
    // A client older than Streamable HTTP is offered the newest legacy revision.
    let (_, old) = service.call_legacy(
        "initialize",
        json!({"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "probe", "version": "0"}}),
        "2024-11-05",
        "",
    );
    assert_eq!(old["result"]["protocolVersion"], "2025-11-25");

    let (code, response) = service.call_legacy(
        "tools/call",
        json!({"name": "server_status", "arguments": {}}),
        "2025-06-18",
        &format!("X-Specdev-Root: {}\r\n", root.display()),
    );
    assert_eq!(code, 200);
    let status: Value = serde_json::from_str(
        response["result"]["content"][0]["text"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(status["protocol"], "2025-06-18");
    assert_eq!(status["project"]["name"], "proj");
}

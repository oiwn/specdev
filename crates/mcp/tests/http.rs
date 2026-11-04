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
        let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reservation.local_addr().unwrap().port();
        drop(reservation);
        let child = Command::new(env!("CARGO_BIN_EXE_specdev-mcp"))
            .env("SPECDEV_MCP_TOKEN", "test-token")
            .env("SPECDEV_MCP_PORT", port.to_string())
            .env("SPECDEV_MCP_DEVICE", "cpu")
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

    fn call(&self, method: &str, arguments: Value, token: &str) -> (u16, Value) {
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
        write!(stream, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nMCP-Protocol-Version: 2026-07-28\r\nMcp-Method: {method}\r\n{name}Content-Length: {}\r\n\r\n{body}", self.port, body.len()).unwrap();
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
fn authenticated_discovery_and_two_clients_without_weights() {
    let service = Service::start();
    assert_eq!(service.call("tools/list", json!({}), "wrong").0, 401);
    let (status, tools) = service.call("tools/list", json!({}), "test-token");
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
                    "test-token",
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
        "test-token",
    );
    assert_eq!(invalid["result"]["isError"], true);
    // A new connection after the failed tool call remains usable.
    let (_, missing) = service.call("tools/call", json!({"name":"decide","arguments":{"state":"context","questions":{"q":{"type":"boolean","instructions":"ready?"}}}}), "test-token");
    assert_eq!(missing["result"]["isError"], true);
    assert!(
        missing["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("model absent")
    );
    assert_eq!(service.call("tools/list", json!({}), "test-token").0, 200);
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

//! Model-free checks of the binary over its Unix socket: no model download
//! or preparation. Requests are raw HTTP/1.1, the way the CLI sends them.
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Server {
    child: Option<Child>,
    socket: PathBuf,
    /// The server's stderr, shown when a request gets no reply.
    log: PathBuf,
}

fn command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_specdev-server"));
    command
        .env("SPECDEV_HOME", home)
        .env_remove("SPECDEV_SERVER_SOCKET")
        .env("SPECDEV_SERVER_DEVICE", "cpu")
        .env("SPECDEV_SERVER_PRELOAD", "0")
        .env("HF_HOME", home.join("empty-model-cache"));
    command
}

impl Server {
    /// Start on `home/specdev-server.sock`; `home` also holds the trust file.
    fn start(home: &Path) -> Self {
        let log = home.join("server.log");
        let child = command(home)
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        let mut server = Self {
            child: Some(child),
            socket: home.join("specdev-server.sock"),
            log,
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while UnixStream::connect(&server.socket).is_err() {
            assert!(
                server.child.as_mut().unwrap().try_wait().unwrap().is_none(),
                "server exited at startup"
            );
            assert!(Instant::now() < deadline, "startup timeout");
            std::thread::sleep(Duration::from_millis(10));
        }
        server
    }

    /// One request; `headers` are raw lines, each ending in `\r\n`.
    fn call(
        &self,
        method: &str,
        path: &str,
        headers: &str,
        body: &str,
    ) -> (u16, String, Value) {
        let mut stream = UnixStream::connect(&self.socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let Some((head, body)) = response.split_once("\r\n\r\n") else {
            panic!(
                "no HTTP reply to {method} {path} (got {response:?}); server log:\n{}",
                std::fs::read_to_string(&self.log).unwrap_or_default()
            );
        };
        let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
        (
            status,
            head.to_ascii_lowercase(),
            serde_json::from_str(body).unwrap_or(Value::Null),
        )
    }

    fn get(&self, path: &str, headers: &str) -> (u16, Value) {
        let (status, _, body) = self.call("GET", path, headers, "");
        (status, body)
    }

    /// SIGTERM, then wait for a clean exit.
    fn terminate(&mut self) {
        let mut child = self.child.take().unwrap();
        let sent = Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "exit status {status}");
                return;
            }
            assert!(Instant::now() < deadline, "graceful shutdown timeout");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn error_code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or("<none>")
}

#[test]
fn status_decide_errors_and_clean_shutdown_without_weights() {
    let home = tempfile::TempDir::new().unwrap();
    let mut server = Server::start(home.path());
    let mode = std::fs::metadata(&server.socket)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    std::thread::scope(|scope| {
        for _ in 0..2 {
            let server = &server;
            scope.spawn(move || {
                let (status, body) = server.get("/v1/status", "");
                assert_eq!(status, 200);
                assert_eq!(body["api"], "v1");
                assert_eq!(body["model"]["state"], "absent");
                assert_eq!(body["queue"]["capacity"], 8);
                assert!(body["project"].is_null());
            });
        }
    });

    let (status, _, body) =
        server.call("POST", "/v1/decide", "", r#"{"state":"x","questions":{}}"#);
    assert_eq!((status, error_code(&body)), (422, "invalid_request"));
    let (status, _, body) = server.call("POST", "/v1/decide", "", "{not json");
    assert_eq!((status, error_code(&body)), (400, "bad_request"));

    let request = json!({"state": "context", "questions": {"q": {"type": "boolean", "instructions": "ready?"}}});
    let (status, _, body) =
        server.call("POST", "/v1/decide", "", &request.to_string());
    assert_eq!((status, error_code(&body)), (503, "model_unavailable"));
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("model absent")
    );
    let (_, body) = server.get("/v1/status", "");
    assert_eq!(body["model"]["state"], "failed");

    let (status, body) = server.get("/v2/status", "");
    assert_eq!((status, error_code(&body)), (404, "not_found"));

    let socket = server.socket.clone();
    server.terminate();
    assert!(!socket.exists(), "shutdown removes the socket");
}

#[test]
fn project_comes_from_root_header_and_trust_file() {
    let home = tempfile::TempDir::new().unwrap();
    let root = home.path().join("proj");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        home.path().join("trusted.toml"),
        format!(
            "[[root]]\npath = \"{}\"\nadded = \"2026-11-10\"\n",
            root.display()
        ),
    )
    .unwrap();
    let server = Server::start(home.path());
    let header = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());

    let (status, body) = server.get("/v1/status", &header(&root.join("src")));
    assert_eq!(status, 200);
    assert_eq!(body["project"]["name"], "proj");
    assert_eq!(body["project"]["root"], root.display().to_string());
    assert!(body["project_error"].is_null());

    let (status, body) = server.get("/v1/project", &header(&root));
    assert_eq!((status, body["name"].as_str()), (200, Some("proj")));

    let other = home.path().join("other");
    let (status, body) = server.get("/v1/project", &header(&other));
    assert_eq!((status, error_code(&body)), (403, "untrusted"));
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("run `specdev init` in")
    );
    let (_, body) = server.get("/v1/status", &header(&other));
    assert!(body["project"].is_null());
    assert!(
        body["project_error"]
            .as_str()
            .unwrap()
            .contains("not trusted")
    );

    let (status, body) = server.get("/v1/project", "");
    assert_eq!((status, error_code(&body)), (400, "bad_request"));
}

#[test]
fn storage_records_projects_and_reset_drops_one() {
    let home = tempfile::TempDir::new().unwrap();
    let roots = ["one", "two"].map(|name| home.path().join(name));
    let mut trust = String::new();
    for root in &roots {
        std::fs::create_dir_all(root.join(".git")).unwrap();
        trust.push_str(&format!("[[root]]\npath = \"{}\"\n", root.display()));
    }
    std::fs::write(home.path().join("trusted.toml"), trust).unwrap();
    let server = Server::start(home.path());
    let header = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let projects = || server.get("/v1/status", "").1["storage"]["projects"].clone();

    let (_, body) = server.get("/v1/status", "");
    assert_eq!(body["storage"]["engine"], "mem");
    assert_eq!(body["storage"]["schema"], 1);
    assert!(body["storage"]["error"].is_null());
    assert_eq!(projects(), 0);

    // Resolving a project records it once, however often it is asked for.
    server.get("/v1/status", &header(&roots[0]));
    server.get("/v1/project", &header(&roots[0]));
    server.get("/v1/project", &header(&roots[1]));
    assert_eq!(projects(), 2);

    let (status, _, body) =
        server.call("POST", "/v1/project/reset", &header(&roots[0]), "");
    assert_eq!((status, body["name"].as_str()), (200, Some("one")));
    assert_eq!(projects(), 1);

    let other = home.path().join("other");
    let (status, _, body) =
        server.call("POST", "/v1/project/reset", &header(&other), "");
    assert_eq!((status, error_code(&body)), (403, "untrusted"));
}

#[test]
fn stale_socket_is_replaced_and_a_second_server_is_refused() {
    let home = tempfile::TempDir::new().unwrap();
    let socket = home.path().join("specdev-server.sock");
    // A crashed server: SIGKILL leaves the socket file with no listener.
    // (Binding a listener in this test process instead is racy: on macOS a
    // server spawned by a parallel test can inherit it before close-on-exec
    // is set, keeping the "stale" socket alive.)
    let mut crashed = Server::start(home.path());
    let mut child = crashed.child.take().unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(socket.exists());
    let server = Server::start(home.path());
    assert_eq!(server.get("/v1/status", "").0, 200);

    let Output { status, stderr, .. } = command(home.path()).output().unwrap();
    assert!(!status.success());
    let stderr = String::from_utf8_lossy(&stderr);
    assert!(stderr.contains("already running"), "{stderr}");
    assert_eq!(
        server.get("/v1/status", "").0,
        200,
        "first server unaffected"
    );
}

#[test]
fn a_regular_file_at_the_socket_path_is_never_removed() {
    let home = tempfile::TempDir::new().unwrap();
    let socket = home.path().join("specdev-server.sock");
    std::fs::write(&socket, "keep me").unwrap();
    let Output { status, stderr, .. } = command(home.path()).output().unwrap();
    assert!(!status.success());
    assert!(String::from_utf8_lossy(&stderr).contains("is not a socket"));
    assert_eq!(std::fs::read_to_string(&socket).unwrap(), "keep me");
}

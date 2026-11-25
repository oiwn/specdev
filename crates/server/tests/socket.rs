//! Checks of the binary over its Unix socket: no network, no key. Requests
//! are raw HTTP/1.1, the way the CLI sends them.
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
        .env_remove("SPECDEV_CALL_LOG")
        // The server loads `.env` from its working directory; keep it in the
        // temporary home so a developer's `.env` and key never reach a test.
        .env_remove("OPENROUTER_API_KEY")
        .env_remove("SURREALDB_HOST")
        .env_remove("SURREALDB_NAMESPACE")
        .env_remove("SURREALDB_NAME")
        .env_remove("SURREALDB_USER")
        .env_remove("SURREALDB_PASSWORD")
        .env_remove("SURREALDB_AUTH_LEVEL")
        .current_dir(home);
    command
}

impl Server {
    /// Start on `home/specdev-server.sock`; `home` also holds the trust file.
    fn start(home: &Path) -> Self {
        Self::start_with(home, &[])
    }

    fn start_with(home: &Path, env: &[(&str, &str)]) -> Self {
        let log = home.join("server.log");
        let child = command(home)
            .envs(env.iter().copied())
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
fn status_decide_errors_and_clean_shutdown_without_a_key() {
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
                assert_eq!(body["model"]["device"], "openrouter");
                assert_eq!(body["decider"]["configured"], false);
                assert_eq!(body["decider"]["model"], "typesafe/jev-1.14");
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
    assert_eq!((status, error_code(&body)), (503, "decider_unconfigured"));
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("OPENROUTER_API_KEY")
    );
    let (_, body) = server.get("/v1/status", "");
    assert_eq!(body["decider"]["configured"], false);
    assert!(body["decider"]["error"].is_null());

    let (status, body) = server.get("/v2/status", "");
    assert_eq!((status, error_code(&body)), (404, "not_found"));

    let socket = server.socket.clone();
    server.terminate();
    assert!(!socket.exists(), "shutdown removes the socket");
}

#[test]
fn health_without_store_settings_is_unconfigured() {
    let home = tempfile::TempDir::new().unwrap();
    let server = Server::start(home.path());
    let (status, body) = server.get("/v1/health", "");
    assert_eq!(status, 200);
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert!(body["uptime_s"].is_u64());
    assert_eq!(body["store"]["state"], "unconfigured");
}

#[test]
fn health_loads_store_settings_from_the_home_env_file() {
    let home = tempfile::TempDir::new().unwrap();
    std::fs::write(
        home.path().join(".env"),
        "SURREALDB_HOST=ws://127.0.0.1:1\n\
         SURREALDB_NAMESPACE=test\n\
         SURREALDB_NAME=specdev\n\
         SURREALDB_USER=root\n\
         SURREALDB_PASSWORD=not-a-real-secret\n",
    )
    .unwrap();
    let server = Server::start(home.path());
    let (status, body) = server.get("/v1/health", "");
    assert_eq!(status, 200);
    assert_eq!(body["store"]["state"], "error");
    let message = body["store"]["message"].as_str().unwrap();
    assert!(!message.contains("not-a-real-secret"), "{message}");
}

/// A trusted project under `home`, for routes that need one.
fn trusted_project(home: &Path) -> PathBuf {
    let root = home.join("proj");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(
        home.join("trusted.toml"),
        format!(
            "[[root]]\npath = \"{}\"\nadded = \"2026-11-25\"\n",
            root.display()
        ),
    )
    .unwrap();
    root
}

/// The mail routes as far as a server without a store goes: the agent
/// header, the project, the query, and the body are checked first, then
/// each route names the missing store. With a store, the routes run the
/// handlers the unit tests drive on a SurrealDB in memory.
#[test]
fn mail_routes_check_the_caller_and_name_a_missing_store() {
    let home = tempfile::TempDir::new().unwrap();
    let root = trusted_project(home.path());
    let server = Server::start(home.path());
    let for_root = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let agent = |dir: &Path, name: &str| {
        format!("{}specdev-agent: {name}\r\n", for_root(dir))
    };
    let body = r#"{"to":"coder","subject":"Unit 2","body":"go"}"#;

    // The agent header is required and must be a valid name.
    let (status, _, reply) =
        server.call("POST", "/v1/mail/send", &for_root(&root), body);
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("specdev-agent")
    );
    let (status, _, reply) =
        server.call("POST", "/v1/mail/send", &agent(&root, "Coder"), body);
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));

    // The project comes from the root header, as on every route.
    let other = home.path().join("other");
    let (status, _, reply) =
        server.call("POST", "/v1/mail/send", &agent(&other, "orch"), body);
    assert_eq!((status, error_code(&reply)), (403, "untrusted"));
    let (status, _, reply) =
        server.call("POST", "/v1/mail/send", "specdev-agent: orch\r\n", body);
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));

    // A malformed body or query is refused before the store is asked.
    let (status, _, reply) =
        server.call("POST", "/v1/mail/send", &agent(&root, "orch"), "{not json");
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    for query in ["wait=abc", "wait=1&wait=2", "last=3", "wait=99999999"] {
        let (status, reply) =
            server.get(&format!("/v1/mail/inbox?{query}"), &agent(&root, "orch"));
        assert_eq!(
            (status, error_code(&reply)),
            (400, "bad_request"),
            "{query}"
        );
    }

    // An id that is no mail id is not found without a store.
    let (status, reply) = server.get("/v1/mail/thread/nope", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), (404, "not_found"));

    // With everything in place, each route says the store is missing.
    let missing = (503, "store_unconfigured");
    let (status, _, reply) =
        server.call("POST", "/v1/mail/send", &agent(&root, "orch"), body);
    assert_eq!((status, error_code(&reply)), missing);
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("SURREALDB_HOST")
    );
    let (status, reply) =
        server.get("/v1/mail/message/mabcde", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), missing, "message");
    let (status, reply) =
        server.get("/v1/mail/thread/tabcde", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), missing, "thread");
    let (status, reply) = server.get("/v1/mail/inbox", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), missing, "inbox");
    let (status, _, reply) = server.call(
        "POST",
        "/v1/mail/close",
        &agent(&root, "orch"),
        r#"{"thread":"tabcde"}"#,
    );
    assert_eq!((status, error_code(&reply)), missing, "close");

    // Only the five mail routes exist.
    let (status, reply) = server.get("/v1/mail/nope", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), (404, "not_found"));
}

#[test]
fn a_mail_route_on_an_unreachable_store_keeps_the_password() {
    let home = tempfile::TempDir::new().unwrap();
    std::fs::write(
        home.path().join(".env"),
        "SURREALDB_HOST=ws://127.0.0.1:1\n\
         SURREALDB_NAMESPACE=test\n\
         SURREALDB_NAME=specdev\n\
         SURREALDB_USER=root\n\
         SURREALDB_PASSWORD=not-a-real-secret\n",
    )
    .unwrap();
    let root = trusted_project(home.path());
    let server = Server::start(home.path());
    let headers = format!(
        "specdev-root: {}\r\nspecdev-agent: orch\r\n",
        root.display()
    );
    let (status, _, reply) = server.call(
        "POST",
        "/v1/mail/send",
        &headers,
        r#"{"to":"coder","subject":"Unit 2","body":"go"}"#,
    );
    assert_eq!((status, error_code(&reply)), (502, "store"));
    let message = reply["error"]["message"].as_str().unwrap();
    assert!(!message.contains("not-a-real-secret"), "{message}");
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
fn cache_records_projects_and_reset_drops_one() {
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
    let projects = || server.get("/v1/status", "").1["cache"]["projects"].clone();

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
fn code_stats_are_cached_per_file_and_follow_edits() {
    let home = tempfile::TempDir::new().unwrap();
    let root = home.path().join("proj");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("target")).unwrap();
    std::fs::write(
        root.join("src/lib.rs"),
        "fn hot(a: bool, b: bool) -> u32 {\n    if a && b { 1 } else { 0 }\n}\n",
    )
    .unwrap();
    std::fs::write(root.join("src/calm.rs"), "fn calm() {}\n").unwrap();
    std::fs::write(root.join("target/gen.rs"), "fn gen() {}\n").unwrap();
    std::fs::write(home.path().join("outside.rs"), "fn out() {}\n").unwrap();
    std::fs::write(
        home.path().join("trusted.toml"),
        format!("[[root]]\npath = \"{}\"\n", root.display()),
    )
    .unwrap();
    let server = Server::start(home.path());
    let header = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let stats = |dir: &Path, paths: Value| {
        let body = json!({ "paths": paths }).to_string();
        let (status, _, body) =
            server.call("POST", "/v1/code/stats", &header(dir), &body);
        (status, body)
    };
    let cache = || server.get("/v1/status", "").1["cache"].clone();

    // A directory walk: sorted, `target/` skipped, raw metrics only.
    let (status, body) = stats(&root, json!(["."]));
    assert_eq!(status, 200, "{body}");
    let files = body["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{body}");
    assert_eq!(files[0]["path"], "src/calm.rs");
    assert_eq!(files[1]["path"], "src/lib.rs");
    let hot = &files[1]["functions"][0];
    assert_eq!(
        (&hot["name"], &hot["line"], &hot["complexity"]),
        (&json!("hot"), &json!(1), &json!(3))
    );
    assert!(hot.get("hotspots").is_none());
    assert_eq!(cache()["files"], 2);
    assert_eq!(cache()["parses"], 2);

    // The same request again parses nothing; so does a subdirectory caller.
    stats(&root, json!(["."]));
    let (_, body) = stats(&root.join("src"), json!(["lib.rs"]));
    assert_eq!(body["files"][0]["path"], "lib.rs");
    assert_eq!(cache()["parses"], 2);

    // An edit re-parses that file only; a broken file is a finding.
    std::fs::write(root.join("src/calm.rs"), "fn calm( {\n// longer now\n")
        .unwrap();
    let (status, body) = stats(&root, json!(["src"]));
    assert_eq!(status, 200);
    let calm = &body["files"][0];
    assert!(
        calm["parse_error"]
            .as_str()
            .unwrap()
            .starts_with("parse error")
    );
    assert_eq!(cache()["parses"], 3);

    // A deleted file leaves the cache on the next walk.
    std::fs::remove_file(root.join("src/calm.rs")).unwrap();
    let (_, body) = stats(&root, json!(["src"]));
    assert_eq!(body["files"].as_array().unwrap().len(), 1);
    assert_eq!(cache()["files"], 1);

    // Paths stay inside the project.
    for bad in ["../outside.rs", "/etc/hosts", "src/missing.rs", ""] {
        let (status, body) = stats(&root, json!([bad]));
        assert_eq!((status, error_code(&body)), (400, "bad_request"), "{bad}");
    }
    std::os::unix::fs::symlink(
        home.path().join("outside.rs"),
        root.join("link.rs"),
    )
    .unwrap();
    let (status, body) = stats(&root, json!(["link.rs"]));
    assert_eq!((status, error_code(&body)), (400, "bad_request"));
    let (status, body) = stats(home.path(), json!(["."]));
    assert_eq!((status, error_code(&body)), (403, "untrusted"));

    // Reset drops the project's files.
    server.call("POST", "/v1/project/reset", &header(&root), "");
    assert_eq!(cache()["files"], 0);
}

#[test]
fn shutdown_route_stops_the_server_and_removes_the_socket() {
    let home = tempfile::TempDir::new().unwrap();
    let mut server = Server::start(home.path());
    let (status, _, body) = server.call("POST", "/v1/shutdown", "", "");
    assert_eq!((status, &body["stopping"]), (200, &json!(true)));
    let mut child = server.child.take().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let exit = loop {
        if let Some(exit) = child.try_wait().unwrap() {
            break exit;
        }
        assert!(Instant::now() < deadline, "shutdown timeout");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(exit.success(), "exit status {exit}");
    assert!(!server.socket.exists(), "shutdown removes the socket");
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
fn servers_started_together_on_a_stale_socket_leave_exactly_one() {
    let home = tempfile::TempDir::new().unwrap();
    let socket = home.path().join("specdev-server.sock");
    // A SIGKILLed server leaves a stale socket; its instance lock is freed.
    let mut crashed = Server::start(home.path());
    let mut child = crashed.child.take().unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(socket.exists());

    let mut children: Vec<Child> = (0..4)
        .map(|_| {
            command(home.path())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    // Losers exit quickly with "already running"; the winner keeps serving.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut refused = 0;
    while refused < 3 {
        assert!(Instant::now() < deadline, "only {refused} of 3 refused");
        for child in &mut children {
            if let Some(status) = child.try_wait().unwrap()
                && !status.success()
                && child.stderr.is_some()
            {
                let mut stderr = String::new();
                child
                    .stderr
                    .take()
                    .unwrap()
                    .read_to_string(&mut stderr)
                    .unwrap();
                assert!(stderr.contains("already running"), "{stderr}");
                refused += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut running: Vec<Child> = children
        .into_iter()
        .filter_map(|mut child| {
            child.try_wait().unwrap().is_none().then_some(child)
        })
        .collect();
    assert_eq!(running.len(), 1, "exactly one server keeps running");
    let winner = Server {
        child: running.pop(),
        socket,
        log: home.path().join("server.log"),
    };
    while UnixStream::connect(&winner.socket).is_err() {
        assert!(Instant::now() < deadline, "winner never listened");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(winner.get("/v1/status", "").0, 200);
}

/// Call-log lines under `home`, waiting up to 2 s for `count` of them
/// (the server appends off the request path).
fn call_log(home: &Path, count: usize) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let mut lines = Vec::new();
        if let Ok(entries) = std::fs::read_dir(home.join("logs")) {
            for entry in entries {
                let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
                lines.extend(
                    text.lines().map(|line| serde_json::from_str(line).unwrap()),
                );
            }
        }
        if lines.len() >= count || Instant::now() >= deadline {
            return lines;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn requests_go_to_the_call_log_with_session_body_and_error() {
    let home = tempfile::TempDir::new().unwrap();
    let server = Server::start(home.path());
    assert_eq!(server.get("/v1/status", "specdev-session: s1\r\n").0, 200);
    let (status, _, _) = server.call("POST", "/v1/decide", "", "{not json");
    assert_eq!(status, 400);

    let log = call_log(home.path(), 2);
    assert_eq!(log.len(), 2, "{log:?}");
    let status_line = log.iter().find(|l| l["path"] == "/v1/status").unwrap();
    assert_eq!(status_line["source"], "server");
    assert_eq!(status_line["method"], "GET");
    assert_eq!(status_line["status"], 200);
    assert_eq!(status_line["session"], "s1");
    assert!(status_line["ms"].is_u64());
    let decide = log.iter().find(|l| l["path"] == "/v1/decide").unwrap();
    assert_eq!(decide["status"], 400);
    assert_eq!(decide["request"], "{not json");
    assert!(decide["error"].as_str().is_some_and(|e| !e.is_empty()));
}

#[test]
fn call_log_off_writes_nothing() {
    let home = tempfile::TempDir::new().unwrap();
    let server = Server::start_with(home.path(), &[("SPECDEV_CALL_LOG", "0")]);
    assert_eq!(server.get("/v1/status", "").0, 200);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!home.path().join("logs").exists());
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

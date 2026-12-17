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
    configured(Command::new(env!("CARGO_BIN_EXE_specdev-server")), home)
}

/// The environment and working directory of every test server, for a
/// binary at any path.
fn configured(mut command: Command, home: &Path) -> Command {
    command
        .env("SPECDEV_HOME", home)
        // An embedded build would otherwise give every test server a store
        // in `home`; the tests that need one opt in.
        .env("SPECDEV_DB_PATH", "off")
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
        let mut command = command(home);
        command.envs(env.iter().copied());
        Self::launch(home, command)
    }

    /// Start `command` on `home/specdev-server.sock`, once it listens.
    fn launch(home: &Path, command: Command) -> Self {
        Self::launch_within(home, command, Duration::from_secs(5))
    }

    /// The same, waiting up to `timeout`. A binary never run before is
    /// assessed by macOS at its first launch, which for a large debug build
    /// takes seconds of waiting before `main` even runs.
    fn launch_within(home: &Path, mut command: Command, timeout: Duration) -> Self {
        let log = home.join("server.log");
        let child = command
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        let mut server = Self {
            child: Some(child),
            socket: home.join("specdev-server.sock"),
            log,
        };
        let deadline = Instant::now() + timeout;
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
        // Several embedded stores starting in parallel can hold a first
        // request for a few seconds while the engine opens.
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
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
                let (status, body) = server.get("/status", "");
                assert_eq!(status, 200);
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
        server.call("POST", "/decide", "", r#"{"state":"x","questions":{}}"#);
    assert_eq!((status, error_code(&body)), (422, "invalid_request"));
    let (status, _, body) = server.call("POST", "/decide", "", "{not json");
    assert_eq!((status, error_code(&body)), (400, "bad_request"));

    let request = json!({"state": "context", "questions": {"q": {"type": "boolean", "instructions": "ready?"}}});
    let (status, _, body) =
        server.call("POST", "/decide", "", &request.to_string());
    assert_eq!((status, error_code(&body)), (503, "decider_unconfigured"));
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("OPENROUTER_API_KEY")
    );
    let (_, body) = server.get("/status", "");
    assert_eq!(body["decider"]["configured"], false);
    assert!(body["decider"]["error"].is_null());

    let (status, body) = server.get("/v2/status", "");
    assert_eq!((status, error_code(&body)), (404, "not_found"));

    let socket = server.socket.clone();
    server.terminate();
    assert!(!socket.exists(), "shutdown removes the socket");
}

/// No store settings: unconfigured in every build, since `command` turns the
/// embedded store off for tests that expect this.
#[test]
fn health_without_store_settings_is_unconfigured() {
    let home = tempfile::TempDir::new().unwrap();
    let server = Server::start(home.path());
    let (status, body) = server.get("/health", "");
    assert_eq!(status, 200);
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert!(body["uptime_s"].is_u64());
    assert_eq!(body["store"]["state"], "unconfigured");
}

/// A server that runs from a copy of the binary says so once that file is
/// replaced the way an install does (a new build renamed over the old one)
/// or removed. This needs no store. The copy is a file macOS has never run,
/// so its first launch is given time (see `launch_within`).
#[test]
fn health_and_status_report_a_binary_replaced_since_startup() {
    let home = tempfile::TempDir::new().unwrap();
    let bin = home.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let installed = bin.join("specdev-server");
    let install = || {
        let incoming = bin.join(".incoming");
        std::fs::copy(env!("CARGO_BIN_EXE_specdev-server"), &incoming).unwrap();
        std::fs::rename(&incoming, &installed).unwrap();
    };

    install();
    let server = Server::launch_within(
        home.path(),
        configured(Command::new(&installed), home.path()),
        Duration::from_secs(60),
    );
    for path in ["/health", "/status"] {
        let (status, body) = server.get(path, "");
        assert_eq!(status, 200, "{body}");
        assert!(
            body.get("stale").is_none(),
            "{path}: not stale, so left out"
        );
    }

    // A reinstall while the server runs: the old build keeps serving.
    install();
    for path in ["/health", "/status"] {
        let (status, body) = server.get(path, "");
        assert_eq!(
            (status, body["stale"].clone()),
            (200, json!(true)),
            "{path}"
        );
    }

    // The binary gone counts the same way.
    std::fs::remove_file(&installed).unwrap();
    for path in ["/health", "/status"] {
        let (status, body) = server.get(path, "");
        assert_eq!(
            (status, body["stale"].clone()),
            (200, json!(true)),
            "{path}"
        );
    }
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
    let (status, body) = server.get("/health", "");
    assert_eq!(status, 200);
    assert_eq!(body["store"]["state"], "error");
    let message = body["store"]["message"].as_str().unwrap();
    assert!(!message.contains("not-a-real-secret"), "{message}");
}

/// A server whose task store is the embedded one in `data`.
#[cfg(feature = "embedded")]
fn embedded(home: &Path, data: &Path) -> Server {
    Server::start_with(home, &[("SPECDEV_DB_PATH", data.to_str().unwrap())])
}

/// A server on the embedded store at its default place: `db` in its home,
/// which the test keeps temporary.
#[cfg(feature = "embedded")]
fn embedded_by_default(home: &Path) -> Server {
    let mut command = command(home);
    command.env_remove("SPECDEV_DB_PATH");
    Server::launch(home, command)
}

/// Without `SURREALDB_HOST` or `SPECDEV_DB_PATH`, an embedded build keeps
/// its store in `db` under its home, for this user alone. The server reports
/// where, stores a task, and lists it again after a restart on the same
/// directory, whose schema is then applied over existing rows.
#[cfg(feature = "embedded")]
#[test]
fn an_embedded_server_serves_tasks_and_keeps_them_across_a_restart() {
    let home = tempfile::TempDir::new().unwrap();
    let root = trusted_project(home.path());
    let mut server = embedded_by_default(home.path());
    let for_root = format!("specdev-root: {}\r\n", root.display());
    let data = home.path().join("db");
    let endpoint = format!("surrealkv://{}", data.display());

    // The first reply comes once the server serves, so the store is open.
    let (status, body) = server.get("/health", "");
    assert_eq!(status, 200, "{body}");
    let store = &body["store"];
    assert_eq!(store["state"], "connected", "{store}");
    assert_eq!(store["endpoint"], endpoint);
    assert_eq!(store["namespace"], "specdev");
    assert!(
        store["version"].as_str().unwrap().starts_with('4'),
        "{store}"
    );
    let mode = std::fs::metadata(&data).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700, "the store is this user's alone");
    let (_, body) = server.get("/status", "");
    assert_eq!(body["store"]["endpoint"], endpoint, "without probing");

    let new =
        r#"{"title":"Embedded task","slug":"embedded-task","kind":"feature"}"#;
    let (status, _, task) = server.call("POST", "/tasks", &for_root, new);
    assert_eq!(status, 200, "{task}");
    assert_eq!(task["title"], "Embedded task");
    assert_eq!(task["project"], "proj");
    let id = task["id"].as_str().unwrap().to_string();
    let (status, list) = server.get("/tasks", &for_root);
    assert_eq!(status, 200, "{list}");
    assert_eq!(list["tasks"].as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list["tasks"][0]["id"], id);

    server.terminate();
    let server = embedded_by_default(home.path());
    let (_, body) = server.get("/health", "");
    assert_eq!(body["store"]["state"], "connected", "{body}");
    let (status, list) = server.get("/tasks", &for_root);
    assert_eq!(status, 200, "{list}");
    assert_eq!(list["tasks"][0]["id"], id, "{list}");
    assert_eq!(list["tasks"][0]["title"], "Embedded task");
}

/// A second server on the same data directory has a socket of its own, so
/// the instance lock lets it start; the embedded store does not. The server
/// exits at startup with the reason, leaves no socket behind, and the first
/// one keeps serving. Once that one is gone, even after a crash, the
/// directory opens again.
#[cfg(feature = "embedded")]
#[test]
fn a_second_server_on_the_same_data_directory_is_refused() {
    let first_home = tempfile::TempDir::new().unwrap();
    let second_home = tempfile::TempDir::new().unwrap();
    let data = tempfile::TempDir::new().unwrap();
    let mut first = embedded(first_home.path(), data.path());
    let (_, body) = first.get("/health", "");
    assert_eq!(body["store"]["state"], "connected", "{body}");

    let mut second = command(second_home.path())
        .env("SPECDEV_DB_PATH", data.path())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        match second.try_wait().unwrap() {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = second.kill();
                let _ = second.wait();
                panic!("the second server kept running on a held data directory");
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    assert!(!status.success(), "exit status {status}");
    let mut stderr = String::new();
    second
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(
        stderr.contains("already open in another process"),
        "{stderr}"
    );
    assert!(
        stderr.contains(&data.path().display().to_string()),
        "{stderr}"
    );
    assert!(
        !second_home.path().join("specdev-server.sock").exists(),
        "no socket is left behind"
    );
    assert_eq!(
        first.get("/status", "").0,
        200,
        "the first server is unaffected"
    );

    let mut crashed = first.child.take().unwrap();
    crashed.kill().unwrap();
    crashed.wait().unwrap();
    let second = embedded(second_home.path(), data.path());
    let (_, body) = second.get("/health", "");
    assert_eq!(body["store"]["state"], "connected", "{body}");
}

/// Export and import run against the embedded store: a backup of one
/// embedded server restores into another and reads back the same.
#[cfg(feature = "embedded")]
#[test]
fn export_and_import_work_against_the_embedded_store() {
    let source_home = tempfile::TempDir::new().unwrap();
    let target_home = tempfile::TempDir::new().unwrap();
    let source_data = tempfile::TempDir::new().unwrap();
    let target_data = tempfile::TempDir::new().unwrap();
    let source_root = trusted_project(source_home.path());
    let target_root = trusted_project(target_home.path());
    let for_root = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let source = embedded(source_home.path(), source_data.path());

    let new =
        r#"{"title":"Exported task","slug":"exported-task","kind":"feature"}"#;
    let (status, _, task) =
        source.call("POST", "/tasks", &for_root(&source_root), new);
    assert_eq!(status, 200, "{task}");
    let (status, backup) = source.get("/export?all=true", &for_root(&source_root));
    assert_eq!(status, 200, "{backup}");
    let projects = backup["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 1, "{backup}");
    assert_eq!(projects[0]["project"]["slug"], "proj");
    assert_eq!(projects[0]["tasks"].as_array().unwrap().len(), 1);

    let target = embedded(target_home.path(), target_data.path());
    let request = json!({"export": backup, "dry_run": false, "replace": false});
    let (status, _, report) = target.call(
        "POST",
        "/import",
        &for_root(&target_root),
        &request.to_string(),
    );
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["projects"][0]["project"], "proj");
    assert_eq!(report["projects"][0]["counts"]["task"], 1);
    assert_eq!(report["projects"][0]["written"], true);
    let (status, restored) =
        target.get("/export?all=true", &for_root(&target_root));
    assert_eq!((status, restored), (200, backup));
}

/// `GET /export?project=<slug>` exports one stored project at the request
/// of any trusted root, and only it: a backup of the second project
/// restores into a fresh embedded server and exports again identically, and
/// into one that already has the project, where it is kept and the backup's
/// rows join the task made there. An invalid slug, the two scopes together,
/// and a missing project are refused, and nothing is created by asking, not
/// even for the asking root.
#[cfg(feature = "embedded")]
#[test]
fn a_named_export_round_trips_into_a_fresh_embedded_store() {
    let source_home = tempfile::TempDir::new().unwrap();
    let target_home = tempfile::TempDir::new().unwrap();
    let source_data = tempfile::TempDir::new().unwrap();
    let target_data = tempfile::TempDir::new().unwrap();
    let roots = trusted_projects(source_home.path(), &["alpha", "beta", "gamma"]);
    let target_root = trusted_project(target_home.path());
    let for_root = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let source = embedded(source_home.path(), source_data.path());

    for (root, slug) in [(&roots[0], "alpha"), (&roots[1], "beta")] {
        let new = format!(
            r#"{{"title":"Task of {slug}","slug":"{slug}-task","kind":"feature"}}"#
        );
        let (status, _, task) =
            source.call("POST", "/tasks", &for_root(root), &new);
        assert_eq!(status, 200, "{task}");
    }

    // From alpha's root: beta alone, neither the caller's nor the store.
    let (status, backup) = source.get("/export?project=beta", &for_root(&roots[0]));
    assert_eq!(status, 200, "{backup}");
    let projects = backup["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 1, "{backup}");
    assert_eq!(projects[0]["project"]["slug"], "beta");
    assert_eq!(projects[0]["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(projects[0]["tasks"][0]["project"], "beta");

    let (status, reply) =
        source.get("/export?project=Not_Slug", &for_root(&roots[0]));
    assert_eq!((status, error_code(&reply)), (422, "invalid_request"));
    let (status, reply) =
        source.get("/export?project=beta&all=true", &for_root(&roots[0]));
    assert_eq!((status, error_code(&reply)), (422, "invalid_request"));
    // gamma's root makes its first store request here.
    let (status, reply) = source.get("/export?project=delta", &for_root(&roots[2]));
    assert_eq!((status, error_code(&reply)), (404, "not_found"));
    let (status, all) = source.get("/export?all=true", &for_root(&roots[0]));
    assert_eq!(status, 200, "{all}");
    let slugs: Vec<&str> = all["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|project| project["project"]["slug"].as_str().unwrap())
        .collect();
    assert_eq!(slugs, ["alpha", "beta"], "nothing was created by asking");

    let target = embedded(target_home.path(), target_data.path());
    let request = json!({"export": backup, "dry_run": false, "replace": false});
    let (status, _, report) = target.call(
        "POST",
        "/import",
        &for_root(&target_root),
        &request.to_string(),
    );
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["projects"][0]["project"], "beta");
    let (status, restored) =
        target.get("/export?project=beta", &for_root(&target_root));
    assert_eq!(status, 200, "{restored}");
    assert_eq!(restored, backup, "exported again identically");

    // The other laptop may already have made a task in that project. Its
    // project record is kept, the backup's rows join that task, and the
    // reply says so.
    let late_home = tempfile::TempDir::new().unwrap();
    let late_data = tempfile::TempDir::new().unwrap();
    let late_root = trusted_projects(late_home.path(), &["beta"]).pop().unwrap();
    let late = embedded(late_home.path(), late_data.path());
    let new = r#"{"title":"Made here","slug":"made-here","kind":"feature"}"#;
    let (status, _, task) = late.call("POST", "/tasks", &for_root(&late_root), new);
    assert_eq!(status, 200, "{task}");
    let (status, before) = late.get("/export?project=beta", &for_root(&late_root));
    assert_eq!(status, 200, "{before}");
    assert_eq!(
        before["projects"][0]["tasks"].as_array().unwrap().len(),
        1,
        "{before}"
    );
    let (status, _, report) = late.call(
        "POST",
        "/import",
        &for_root(&late_root),
        &request.to_string(),
    );
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["projects"][0]["project_kept"], true, "{report}");
    assert_eq!(report["projects"][0]["counts"]["project"], 0, "{report}");
    let (status, merged) = late.get("/export?project=beta", &for_root(&late_root));
    assert_eq!(status, 200, "{merged}");
    let tasks = merged["projects"][0]["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2, "{merged}");
    assert!(
        tasks.contains(&before["projects"][0]["tasks"][0]),
        "{tasks:?}"
    );
    assert!(
        tasks.contains(&backup["projects"][0]["tasks"][0]),
        "{tasks:?}"
    );
    assert_eq!(
        merged["projects"][0]["project"], before["projects"][0]["project"],
        "the project record is the one that was kept"
    );
}

/// `all`, a named project, and an import need no trusted root: the request
/// or the file names every project involved, so the caller's folder is no
/// part of them. All three work from a folder in no git repository, as a
/// home directory is, from a git root that was never trusted, and with no
/// root header at all, and give the same answers as from a trusted root.
/// The caller's own export is refused from both folders as before, and
/// none of it creates a record.
#[cfg(feature = "embedded")]
#[test]
fn all_named_and_import_need_no_trusted_root() {
    let source_home = tempfile::TempDir::new().unwrap();
    let target_home = tempfile::TempDir::new().unwrap();
    let source_data = tempfile::TempDir::new().unwrap();
    let target_data = tempfile::TempDir::new().unwrap();
    let roots = trusted_projects(source_home.path(), &["proj", "later"]);
    let for_root = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let source = embedded(source_home.path(), source_data.path());

    let new =
        r#"{"title":"Exported task","slug":"exported-task","kind":"feature"}"#;
    let (status, _, task) =
        source.call("POST", "/tasks", &for_root(&roots[0]), new);
    assert_eq!(status, 200, "{task}");

    let outside = source_home.path().join("home");
    std::fs::create_dir(&outside).unwrap();
    let untrusted = source_home.path().join("other");
    std::fs::create_dir_all(untrusted.join(".git")).unwrap();

    // The caller's own export is still refused from a folder in no git
    // repository and from a git root that was never trusted.
    for from in [&outside, &untrusted] {
        let (status, reply) = source.get("/export", &for_root(from));
        assert_eq!(
            (status, error_code(&reply)),
            (403, "untrusted"),
            "from {}",
            from.display()
        );
    }
    let (_, reply) = source.get("/export", &for_root(&outside));
    assert_eq!(
        reply["error"]["message"],
        json!(format!(
            "not in a project: {} is not inside a git repository",
            outside.display()
        ))
    );

    // `all` asked from the trusted root of a project with no record yet is
    // the same document as the named export, and creates no record.
    let (status, named) = source.get("/export?project=proj", &for_root(&roots[0]));
    assert_eq!(status, 200, "{named}");
    let (status, all) = source.get("/export?all=true", &for_root(&roots[1]));
    assert_eq!(status, 200, "{all}");
    let slugs: Vec<&str> = all["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|project| project["project"]["slug"].as_str().unwrap())
        .collect();
    assert_eq!(slugs, ["proj"], "nothing was created by asking");
    assert_eq!(all["projects"][0], named["projects"][0]);

    // From anywhere else, and with no root header, both read the same.
    let callers = [for_root(&outside), for_root(&untrusted), String::new()];
    for headers in &callers {
        let (status, reply) = source.get("/export?project=proj", headers);
        assert_eq!((status, reply), (200, named.clone()), "named, {headers:?}");
        let (status, reply) = source.get("/export?all=true", headers);
        assert_eq!((status, reply), (200, all.clone()), "all, {headers:?}");
    }

    // The file restores from each of them. `replace` lets it restore again
    // over the rows the restore before wrote; a second plain one would
    // clash with them.
    let target = embedded(target_home.path(), target_data.path());
    let request = json!({"export": all, "dry_run": false, "replace": true});
    for headers in &callers {
        let (status, _, report) =
            target.call("POST", "/import", headers, &request.to_string());
        assert_eq!(status, 200, "{report}");
        assert_eq!(report["projects"][0]["project"], "proj");
        assert_eq!(report["projects"][0]["counts"]["task"], 1);
        assert_eq!(report["projects"][0]["written"], true);
    }
    let (status, restored) = target.get("/export?all=true", &for_root(&outside));
    assert_eq!((status, restored), (200, all), "exported again identically");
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

/// Trusted projects under `home`, one folder per name, all in its trust
/// file.
#[cfg(feature = "embedded")]
fn trusted_projects(home: &Path, names: &[&str]) -> Vec<PathBuf> {
    let mut trust = String::new();
    let roots = names
        .iter()
        .map(|name| {
            let root = home.join(name);
            std::fs::create_dir_all(root.join(".git")).unwrap();
            trust.push_str(&format!(
                "[[root]]\npath = \"{}\"\nadded = \"2026-11-25\"\n",
                root.display()
            ));
            root
        })
        .collect();
    std::fs::write(home.join("trusted.toml"), trust).unwrap();
    roots
}

/// The project routes use the same trusted root as every scoped call, need no
/// agent header, and validate a patch before naming a missing store.
#[test]
fn project_routes_require_a_trusted_root_and_name_a_missing_store() {
    let home = tempfile::TempDir::new().unwrap();
    let root = trusted_project(home.path());
    let server = Server::start(home.path());
    let for_root = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let missing = (503, "store_unconfigured");
    let patch = r#"{"name":"Renamed","status":"paused"}"#;

    let (status, _, reply) = server.call("GET", "/projects", "", "");
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    let other = home.path().join("other");
    let (status, _, reply) = server.call("GET", "/projects", &for_root(&other), "");
    assert_eq!((status, error_code(&reply)), (403, "untrusted"));

    let (status, _, reply) = server.call("GET", "/projects", &for_root(&root), "");
    assert_eq!((status, error_code(&reply)), missing);
    let (status, _, reply) =
        server.call("GET", "/projects/other", &for_root(&root), "");
    assert_eq!((status, error_code(&reply)), missing);
    let (status, _, reply) =
        server.call("POST", "/projects/other/set", &for_root(&root), patch);
    assert_eq!((status, error_code(&reply)), missing);

    let (status, _, reply) =
        server.call("POST", "/projects/Bad/set", &for_root(&root), patch);
    assert_eq!((status, error_code(&reply)), (422, "invalid_request"));
    let (status, _, reply) =
        server.call("POST", "/projects/other/set", &for_root(&root), "{}");
    assert_eq!((status, error_code(&reply)), (422, "invalid_request"));
    let (status, _, reply) =
        server.call("POST", "/projects/other/set", &for_root(&root), "{not json");
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
}

/// `POST /projects/{slug}/rename` trusts the same root as the other project
/// routes, checks the body and both slugs before the store, and then names
/// a missing store. The move itself runs in the handler tests on `mem://`.
#[test]
fn project_rename_checks_the_caller_and_slugs_and_names_a_missing_store() {
    let home = tempfile::TempDir::new().unwrap();
    let root = trusted_project(home.path());
    let server = Server::start(home.path());
    let for_root = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let rename = |to: &str| format!(r#"{{"to":"{to}"}}"#);

    let (status, _, reply) =
        server.call("POST", "/projects/old/rename", "", &rename("new"));
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    let other = home.path().join("other");
    let (status, _, reply) = server.call(
        "POST",
        "/projects/old/rename",
        &for_root(&other),
        &rename("new"),
    );
    assert_eq!((status, error_code(&reply)), (403, "untrusted"));

    // Checked before the store: the body, both slugs, and a same-slug rename.
    let (status, _, reply) = server.call(
        "POST",
        "/projects/old/rename",
        &for_root(&root),
        "{not json",
    );
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    for (path, body) in [
        ("/projects/old/rename", r#"{"dry_run":true}"#.to_string()),
        ("/projects/Bad/rename", rename("new")),
        ("/projects/old/rename", rename("Bad")),
        ("/projects/old/rename", rename("old")),
    ] {
        let (status, _, reply) = server.call("POST", path, &for_root(&root), &body);
        assert_eq!(
            (status, error_code(&reply)),
            (422, "invalid_request"),
            "{path} {body}"
        );
    }

    // With everything in place, the route says the store is missing.
    let (status, _, reply) = server.call(
        "POST",
        "/projects/old/rename",
        &for_root(&root),
        &rename("new"),
    );
    assert_eq!((status, error_code(&reply)), (503, "store_unconfigured"));
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("SURREALDB_HOST")
    );
}

/// Only the caller's own export needs the trusted root: without one it is
/// refused, and with one it names the missing store. `all`, a named
/// project, and an import ask nothing of the caller, so from a folder that
/// is no project, or with no root header, each is checked for what it asks
/// and then names the missing store too. Only import (and the files route,
/// below) raises the body limit, including when call logging buffers the
/// request before extraction.
#[test]
fn the_callers_export_needs_the_trusted_root_and_import_the_body_limit() {
    let home = tempfile::TempDir::new().unwrap();
    let root = trusted_project(home.path());
    let server = Server::start_with(home.path(), &[("SPECDEV_CALL_LOG", "1")]);
    let for_root = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let outside = home.path().join("home");
    let outside_root = for_root(&outside);
    let missing = (503, "store_unconfigured");
    let backup = json!({
        "export": {"format": 1, "exported_at": 0, "projects": []}
    })
    .to_string();

    let (status, _, reply) = server.call("GET", "/export", "", "");
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    let (status, _, reply) = server.call("GET", "/export", &outside_root, "");
    assert_eq!((status, error_code(&reply)), (403, "untrusted"));
    let (status, _, reply) = server.call("GET", "/export", &for_root(&root), "");
    assert_eq!((status, error_code(&reply)), missing);

    for path in ["/export?all=true", "/export?project=alpha"] {
        for headers in [outside_root.as_str(), ""] {
            let (status, _, reply) = server.call("GET", path, headers, "");
            assert_eq!(
                (status, error_code(&reply)),
                missing,
                "{path} with {headers:?}"
            );
        }
    }

    // An import with a project to write names the store the same way; one
    // with nothing to write is accepted without asking it.
    let mut one = serde_json::from_str::<Value>(&backup).unwrap();
    one["export"]["projects"] = json!([{
        "project": {
            "slug": "alpha", "name": "Alpha", "description": "",
            "status": "active", "created": 0, "updated": 0
        },
        "tasks": [], "task_events": [], "task_links": [],
        "threads": [], "messages": [], "cursors": []
    }]);
    for headers in [outside_root.as_str(), ""] {
        let (status, _, reply) =
            server.call("POST", "/import", headers, &one.to_string());
        assert_eq!((status, error_code(&reply)), missing, "{headers:?}");
    }
    let (status, _, reply) = server.call("POST", "/import", "", &backup);
    assert_eq!((status, &reply["projects"]), (200, &json!([])), "{reply:?}");

    let mut large = serde_json::from_str::<Value>(&backup).unwrap();
    large["padding"] = json!("x".repeat(70 * 1024));
    let (status, _, reply) =
        server.call("POST", "/import", &for_root(&root), &large.to_string());
    assert_eq!((status, &reply["projects"]), (200, &json!([])), "{reply:?}");

    // The call-log middleware still enforces 64 KiB everywhere else.
    let large_decide = json!({
        "state": "x".repeat(70 * 1024),
        "questions": {}
    })
    .to_string();
    let (status, _, reply) = server.call("POST", "/decide", "", &large_decide);
    assert_eq!((status, error_code(&reply)), (413, "bad_request"));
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
        server.call("POST", "/mail/send", &for_root(&root), body);
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("specdev-agent")
    );
    let (status, _, reply) =
        server.call("POST", "/mail/send", &agent(&root, "Coder"), body);
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));

    // The project comes from the root header, as on every route.
    let other = home.path().join("other");
    let (status, _, reply) =
        server.call("POST", "/mail/send", &agent(&other, "orch"), body);
    assert_eq!((status, error_code(&reply)), (403, "untrusted"));
    let (status, _, reply) =
        server.call("POST", "/mail/send", "specdev-agent: orch\r\n", body);
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));

    // A malformed body or query is refused before the store is asked.
    let (status, _, reply) =
        server.call("POST", "/mail/send", &agent(&root, "orch"), "{not json");
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    for query in ["wait=abc", "wait=1&wait=2", "last=3", "wait=99999999"] {
        let (status, reply) =
            server.get(&format!("/mail/inbox?{query}"), &agent(&root, "orch"));
        assert_eq!(
            (status, error_code(&reply)),
            (400, "bad_request"),
            "{query}"
        );
    }

    // An id that is no mail id is not found without a store.
    let (status, reply) = server.get("/mail/thread/nope", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), (404, "not_found"));
    let (status, reply) = server.get("/mail/threads/nope", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), (404, "not_found"));

    // The read-only watch routes need the agent and trusted root too.
    for path in ["/mail/threads", "/mail/threads/tabcde"] {
        let (status, reply) = server.get(path, &for_root(&root));
        assert_eq!((status, error_code(&reply)), (400, "bad_request"), "{path}");
        let (status, reply) = server.get(path, &agent(&other, "orch"));
        assert_eq!((status, error_code(&reply)), (403, "untrusted"), "{path}");
    }

    // With everything in place, each route says the store is missing.
    let missing = (503, "store_unconfigured");
    let (status, _, reply) =
        server.call("POST", "/mail/send", &agent(&root, "orch"), body);
    assert_eq!((status, error_code(&reply)), missing);
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("SURREALDB_HOST")
    );
    let (status, reply) = server.get("/mail/message/mabcde", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), missing, "message");
    let (status, reply) = server.get("/mail/thread/tabcde", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), missing, "thread");
    let (status, reply) = server.get("/mail/inbox", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), missing, "inbox");
    let (status, _, reply) = server.call(
        "POST",
        "/mail/close",
        &agent(&root, "orch"),
        r#"{"thread":"tabcde"}"#,
    );
    assert_eq!((status, error_code(&reply)), missing, "close");
    let (status, reply) = server.get("/mail/threads", &agent(&root, "operator"));
    assert_eq!((status, error_code(&reply)), missing, "threads");
    let (status, reply) =
        server.get("/mail/threads/tabcde", &agent(&root, "operator"));
    assert_eq!((status, error_code(&reply)), missing, "thread detail");

    // Only those mail routes exist.
    let (status, reply) = server.get("/mail/nope", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), (404, "not_found"));
}

/// The read-only mail watch routes on the embedded store: list every thread
/// of the caller's project (open and closed, newest first, with counts),
/// read one thread with its messages, leave `orch`'s inbox unchanged, and
/// never show another project's threads.
#[cfg(feature = "embedded")]
#[test]
fn mail_watch_routes_list_and_read_threads_without_marking_them_seen() {
    let home = tempfile::TempDir::new().unwrap();
    let data = tempfile::TempDir::new().unwrap();
    let roots = trusted_projects(home.path(), &["alpha", "beta"]);
    let (alpha, beta) = (&roots[0], &roots[1]);
    let server = embedded(home.path(), data.path());
    let headers = |root: &Path, agent: &str| {
        format!(
            "specdev-root: {}\r\nspecdev-agent: {agent}\r\n",
            root.display()
        )
    };
    let send = |root: &Path, agent: &str, body: Value| -> Value {
        let (status, _, sent) = server.call(
            "POST",
            "/mail/send",
            &headers(root, agent),
            &body.to_string(),
        );
        assert_eq!(status, 200, "{sent}");
        sent
    };

    // Alpha: an open thread with a reply from coder, and a closed thread.
    let first = send(
        alpha,
        "orch",
        json!({"to": "coder", "subject": "Unit 2", "body": "implement unit 2"}),
    );
    let first_thread = first["thread"].as_str().unwrap().to_string();
    let second = send(
        alpha,
        "orch",
        json!({"to": "coder", "subject": "Closed", "body": "finished"}),
    );
    let second_thread = second["thread"].as_str().unwrap().to_string();
    let (status, _, closed) = server.call(
        "POST",
        "/mail/close",
        &headers(alpha, "orch"),
        &json!({"thread": &second_thread}).to_string(),
    );
    assert_eq!(status, 200, "{closed}");
    assert_eq!(closed["status"], "closed");
    let reply = send(
        alpha,
        "coder",
        json!({
            "to": "orch", "thread": &first_thread,
            "kind": "report", "body": "done",
        }),
    );
    // Beta: a thread of another project, which must never appear in alpha.
    let beta_sent = send(
        beta,
        "orch",
        json!({"to": "coder", "subject": "Elsewhere", "body": "other"}),
    );
    let beta_thread = beta_sent["thread"].as_str().unwrap().to_string();

    let orch = headers(alpha, "orch");
    let operator = headers(alpha, "operator");
    let (status, inbox_before) = server.get("/mail/inbox", &orch);
    assert_eq!(status, 200, "{inbox_before}");
    assert_eq!(
        inbox_before["threads"].as_array().unwrap().len(),
        1,
        "{inbox_before}"
    );
    assert_eq!(
        inbox_before["threads"][0]["thread"]["id"],
        first_thread.as_str()
    );
    assert_eq!(inbox_before["threads"][0]["unseen"], 1);
    assert_eq!(inbox_before["threads"][0]["latest"], reply["id"]);

    // Any caller of the project sees every thread, newest activity first.
    let (status, listed) = server.get("/mail/threads", &operator);
    assert_eq!(status, 200, "{listed}");
    let threads = listed["threads"].as_array().unwrap();
    assert_eq!(
        threads
            .iter()
            .map(|thread| thread["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [first_thread.as_str(), second_thread.as_str()],
        "newest activity first, open and closed"
    );
    assert_eq!(threads[0]["subject"], "Unit 2");
    assert_eq!(
        threads[0]["participants"],
        json!(["orch@alpha", "coder@alpha"])
    );
    assert_eq!(threads[0]["count"], 2);
    assert_eq!(threads[0]["status"], "open");
    assert_eq!(threads[1]["subject"], "Closed");
    assert_eq!(threads[1]["count"], 1);
    assert_eq!(threads[1]["status"], "closed");
    assert!(
        threads[0]["updated"].as_i64().unwrap()
            > threads[1]["updated"].as_i64().unwrap()
    );

    // One thread with all its messages, oldest first.
    let (status, detail) =
        server.get(&format!("/mail/threads/{first_thread}"), &operator);
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["thread"]["id"], first_thread.as_str());
    assert_eq!(detail["thread"]["status"], "open");
    assert_eq!(detail["thread"]["updated"], threads[0]["updated"]);
    let messages = detail["messages"].as_array().unwrap();
    assert_eq!(
        messages
            .iter()
            .map(|message| message["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [first["id"].as_str().unwrap(), reply["id"].as_str().unwrap()],
        "oldest first"
    );
    assert_eq!(messages[0]["body"], "implement unit 2");
    assert_eq!(messages[1]["kind"], "report");
    let (status, closed_detail) =
        server.get(&format!("/mail/threads/{second_thread}"), &operator);
    assert_eq!(status, 200, "{closed_detail}");
    assert_eq!(closed_detail["thread"]["status"], "closed");
    assert_eq!(closed_detail["messages"].as_array().unwrap().len(), 1);

    // Reading as `orch` through both routes leaves its inbox unchanged.
    let (status, orch_listed) = server.get("/mail/threads", &orch);
    assert_eq!((status, orch_listed), (200, listed.clone()));
    let (status, orch_detail) =
        server.get(&format!("/mail/threads/{first_thread}"), &orch);
    assert_eq!((status, orch_detail), (200, detail.clone()));
    let (status, inbox_after) = server.get("/mail/inbox", &orch);
    assert_eq!(
        (status, inbox_after),
        (200, inbox_before.clone()),
        "reading through the watch routes does not mark anything seen"
    );

    // The TUI's caller name `tui` reads both routes too, and leaves no
    // cursor or inbox state for anyone, `tui` included.
    let tui = headers(alpha, "tui");
    let for_alpha = format!("specdev-root: {}\r\n", alpha.display());
    let (status, exported_before) = server.get("/export?project=alpha", &for_alpha);
    assert_eq!(status, 200, "{exported_before}");
    assert!(
        exported_before["projects"][0]["cursors"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{exported_before}"
    );
    let (status, tui_listed) = server.get("/mail/threads", &tui);
    assert_eq!((status, tui_listed), (200, listed.clone()));
    let (status, tui_detail) =
        server.get(&format!("/mail/threads/{first_thread}"), &tui);
    assert_eq!((status, tui_detail), (200, detail.clone()));
    let (status, inbox_after_tui) = server.get("/mail/inbox", &orch);
    assert_eq!(
        (status, inbox_after_tui),
        (200, inbox_before.clone()),
        "tui reading leaves orch's unseen inbox unchanged"
    );
    let (status, exported_after) = server.get("/export?project=alpha", &for_alpha);
    assert_eq!(
        (status, exported_after),
        (200, exported_before),
        "tui reading moves no cursor and creates no inbox state"
    );

    // Another project's thread is hidden from alpha, and beta sees its own.
    let (status, hidden) =
        server.get(&format!("/mail/threads/{beta_thread}"), &orch);
    assert_eq!((status, error_code(&hidden)), (404, "not_found"));
    let (status, beta_listed) =
        server.get("/mail/threads", &headers(beta, "operator"));
    assert_eq!(status, 200, "{beta_listed}");
    assert_eq!(
        beta_listed["threads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|thread| thread["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [beta_thread.as_str()]
    );
}

/// The task routes trust the same root as mail, default a missing actor to
/// `operator`, and name a missing store. A successful create/get round trip
/// runs in the handler tests on `mem://`; like the mail socket tests, this
/// boundary checks identity and an unconfigured store without a database.
#[test]
fn task_routes_require_a_trusted_root_and_name_a_missing_store() {
    let home = tempfile::TempDir::new().unwrap();
    let root = trusted_project(home.path());
    let server = Server::start(home.path());
    let for_root = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let agent = |dir: &Path, name: &str| {
        format!("{}specdev-agent: {name}\r\n", for_root(dir))
    };
    let body = r#"{"title":"Stored task","slug":"stored-task","kind":"feature"}"#;
    let missing = (503, "store_unconfigured");

    let other = home.path().join("other");
    let (status, _, reply) =
        server.call("POST", "/tasks", &agent(&other, "orch"), body);
    assert_eq!((status, error_code(&reply)), (403, "untrusted"));
    let (status, reply) = server.get("/tasks/a234", &agent(&other, "orch"));
    assert_eq!((status, error_code(&reply)), (403, "untrusted"));
    let (status, _, reply) =
        server.call("POST", "/tasks", "specdev-agent: orch\r\n", body);
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    let (status, _, reply) =
        server.call("POST", "/tasks", &agent(&root, "Orch"), body);
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    let (status, _, reply) =
        server.call("POST", "/tasks", &for_root(&root), "{not json");
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));

    // Tasks may be worked by the operator: no agent header is not an error.
    let (status, _, reply) = server.call("POST", "/tasks", &for_root(&root), body);
    assert_eq!((status, error_code(&reply)), missing);
    let (status, _, reply) =
        server.call("POST", "/tasks", &agent(&root, "orch"), body);
    assert_eq!((status, error_code(&reply)), missing);

    let (status, reply) = server.get("/tasks/a234", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), missing, "get");
    let (status, reply) =
        server.get("/tasks?status=draft&label=api", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), missing, "list");
    let (status, reply) =
        server.get("/tasks/a234?fields=short", &agent(&root, "orch"));
    assert_eq!(
        (status, error_code(&reply)),
        (422, "invalid_request"),
        "projection"
    );
    let (status, reply) = server.get("/tasks?status=nope", &agent(&root, "orch"));
    assert_eq!(
        (status, error_code(&reply)),
        (422, "invalid_request"),
        "filter"
    );

    for (path, request) in [
        (
            "/tasks/a234/set",
            r#"{"version":1,"patch":{"title":"Renamed"}}"#,
        ),
        ("/tasks/a234/approve", r#"{"version":1,"note":"approved"}"#),
        ("/tasks/a234/delete", r#"{"version":1}"#),
        (
            "/tasks/a234/scope",
            r#"{"version":1,"add":["src"],"reason":"a new boundary"}"#,
        ),
        (
            "/tasks/a234/move",
            r#"{"version":1,"status":"in-progress","stage":"implement"}"#,
        ),
        (
            "/tasks/a234/move",
            r#"{"version":1,"status":"done","accept":"every criterion passes"}"#,
        ),
        ("/tasks/a234/comment", r#"{"kind":"report","body":"done"}"#),
        (
            "/tasks/a234/link",
            r#"{"version":1,"to":"b234","kind":"relates"}"#,
        ),
    ] {
        let (status, _, reply) =
            server.call("POST", path, &agent(&root, "orch"), request);
        assert_eq!((status, error_code(&reply)), missing, "{path}");
    }
    let (status, reply) = server.get("/tasks/a234/events", &agent(&root, "orch"));
    assert_eq!((status, error_code(&reply)), missing, "events");
}

/// The files and conflicts routes trust the same root as the other task
/// routes, check their body and query before the store, and then name a
/// missing store. Only the files route takes a body past the common limit.
#[test]
fn files_and_conflicts_routes_check_the_caller_and_name_a_missing_store() {
    let home = tempfile::TempDir::new().unwrap();
    let root = trusted_project(home.path());
    // Call logging reads the body before the router does, so it is on: the
    // files route's larger limit has to hold there too.
    let server = Server::start_with(home.path(), &[("SPECDEV_CALL_LOG", "1")]);
    let for_root = |dir: &Path| format!("specdev-root: {}\r\n", dir.display());
    let agent = |dir: &Path, name: &str| {
        format!("{}specdev-agent: {name}\r\n", for_root(dir))
    };
    let missing = (503, "store_unconfigured");
    let other = home.path().join("other");

    // The project comes from the root header, as on every route.
    let (status, _, reply) = server.call(
        "POST",
        "/tasks/a234/files",
        &agent(&other, "orch"),
        r#"{"files":["src/lib.rs"]}"#,
    );
    assert_eq!((status, error_code(&reply)), (403, "untrusted"));
    let (status, reply) = server.get("/tasks/a234/files", &agent(&other, "orch"));
    assert_eq!((status, error_code(&reply)), (403, "untrusted"));
    let (status, reply) = server.get("/tasks/conflicts", &agent(&other, "orch"));
    assert_eq!((status, error_code(&reply)), (403, "untrusted"));
    let (status, reply) = server.get("/tasks/conflicts", "");
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));

    // A malformed body or query is refused before the store is asked.
    let (status, _, reply) =
        server.call("POST", "/tasks/a234/files", &for_root(&root), "{not json");
    assert_eq!((status, error_code(&reply)), (400, "bad_request"));
    for (body, status) in [
        (r#"{"files":["/abs.rs"]}"#, 422),
        (r#"{"files":["a.rs","a.rs"]}"#, 422),
        // `files` is required: an absent list must not clear the set.
        (r#"{"other":[]}"#, 422),
    ] {
        let (got, _, reply) =
            server.call("POST", "/tasks/a234/files", &for_root(&root), body);
        assert_eq!(
            (got, error_code(&reply)),
            (status, "invalid_request"),
            "{body}"
        );
    }
    for query in ["last=3", "task=a234&task=b234", "task="] {
        let (status, reply) =
            server.get(&format!("/tasks/conflicts?{query}"), &for_root(&root));
        assert_eq!(
            (status, error_code(&reply)),
            (400, "bad_request"),
            "{query}"
        );
    }

    // With everything in place, each names the missing store.
    let (status, _, reply) = server.call(
        "POST",
        "/tasks/a234/files",
        &for_root(&root),
        r#"{"files":["src/lib.rs"]}"#,
    );
    assert_eq!((status, error_code(&reply)), missing, "set files");
    let (status, reply) = server.get("/tasks/a234/files", &for_root(&root));
    assert_eq!((status, error_code(&reply)), missing, "files");
    let (status, reply) = server.get("/tasks/conflicts", &for_root(&root));
    assert_eq!((status, error_code(&reply)), missing, "conflicts");
    let (status, reply) =
        server.get("/tasks/conflicts?task=a234", &for_root(&root));
    assert_eq!(
        (status, error_code(&reply)),
        missing,
        "one task's conflicts"
    );

    // The files route takes a body past the 64 KiB every other route keeps;
    // the rest are still refused theirs.
    let many = json!({
        "files": (0..3_000).map(|n| format!("src/dir-{n}/module-{n}.rs")).collect::<Vec<_>>()
    })
    .to_string();
    assert!(many.len() > 65_536);
    let (status, _, reply) =
        server.call("POST", "/tasks/a234/files", &for_root(&root), &many);
    assert_eq!(
        (status, error_code(&reply)),
        missing,
        "a large file set reaches the store"
    );
    let large = json!({"version": 1, "patch": {"title": "x".repeat(70 * 1024)}})
        .to_string();
    let (status, _, reply) =
        server.call("POST", "/tasks/a234/set", &for_root(&root), &large);
    assert_eq!((status, error_code(&reply)), (413, "bad_request"));
}

/// A task created, approved, and moved to `ready` through the routes.
#[cfg(feature = "embedded")]
fn ready_task(server: &Server, agent: &str, slug: &str) -> Value {
    let new = format!(r#"{{"title":"{slug}","slug":"{slug}","kind":"feature"}}"#);
    let (status, _, task) = server.call("POST", "/tasks", agent, &new);
    assert_eq!(status, 200, "{task}");
    let id = task["id"].as_str().unwrap().to_string();
    let (status, _, task) = server.call(
        "POST",
        &format!("/tasks/{id}/approve"),
        agent,
        r#"{"version":1}"#,
    );
    assert_eq!(status, 200, "{task}");
    let (status, _, task) = server.call(
        "POST",
        &format!("/tasks/{id}/move"),
        agent,
        r#"{"version":2,"status":"ready"}"#,
    );
    assert_eq!(status, 200, "{task}");
    task
}

/// The task → files graph on the embedded store. A set replaces a task's
/// files as a whole and reads back sorted, by id or by slug; the conflicts
/// read lists the open pairs that share a file; a start on an in-progress
/// task's files is refused by name until a reason is given, which both
/// timelines then record; and a limit refuses a start before any of that.
#[cfg(feature = "embedded")]
#[test]
fn files_conflicts_and_the_overlap_guard_work_against_the_embedded_store() {
    let home = tempfile::TempDir::new().unwrap();
    let data = tempfile::TempDir::new().unwrap();
    let root = trusted_project(home.path());
    let server = embedded(home.path(), data.path());
    let worker = format!(
        "specdev-root: {}\r\nspecdev-agent: worker-1\r\n",
        root.display()
    );
    let first = ready_task(&server, &worker, "first-task");
    let second = ready_task(&server, &worker, "second-task");
    let (first, second) = (
        first["id"].as_str().unwrap(),
        second["id"].as_str().unwrap(),
    );
    let set_files = |id: &str, files: Value| -> Value {
        let (status, _, reply) = server.call(
            "POST",
            &format!("/tasks/{id}/files"),
            &worker,
            &json!({ "files": files }).to_string(),
        );
        assert_eq!(status, 200, "{reply}");
        reply
    };

    // The whole set at once, stored sorted; replacing drops the rest.
    let stored = json!({"task": first, "files": ["src/lib.rs", "src/main.rs"]});
    assert_eq!(
        set_files(first, json!(["src/main.rs", "src/lib.rs"])),
        stored
    );
    let (status, reply) = server.get("/tasks/first-task/files", &worker);
    assert_eq!((status, reply), (200, stored.clone()));
    let reply = set_files(second, json!(["docs/new.md", "src/lib.rs"]));
    assert_eq!(reply["files"], json!(["docs/new.md", "src/lib.rs"]));
    assert_eq!(set_files(first, json!([]))["files"], json!([]));
    assert_eq!(
        set_files(first, json!(["src/lib.rs", "src/main.rs"])),
        stored
    );

    // Starting the first makes it worker-1's.
    let start = |version: u64, extra: &str| {
        format!(
            r#"{{"version":{version},"status":"in-progress","stage":"implement"{extra}}}"#
        )
    };
    let (status, _, task) = server.call(
        "POST",
        &format!("/tasks/{first}/move"),
        &worker,
        &start(3, ""),
    );
    assert_eq!(status, 200, "{task}");
    assert_eq!(
        (task["status"].clone(), task["assignee"].clone()),
        (json!("in-progress"), json!("worker-1"))
    );

    // The pair, whichever of the two is in progress; one task's pairs by slug.
    let (a, b) = if first < second {
        (first, second)
    } else {
        (second, first)
    };
    let pair = json!({"a": a, "b": b, "paths": ["src/lib.rs"]});
    let (status, reply) = server.get("/tasks/conflicts", &worker);
    assert_eq!((status, reply), (200, json!({"conflicts": [pair]})));
    let (status, reply) = server.get("/tasks/conflicts?task=second-task", &worker);
    assert_eq!((status, reply), (200, json!({"conflicts": [pair]})));
    let (status, reply) = server.get("/tasks/conflicts?task=zzzz", &worker);
    assert_eq!((status, error_code(&reply)), (404, "not_found"));

    // The second shares src/lib.rs with the first: refused, naming the task
    // and the file; a limit refuses first; a reason lets it through.
    let path = format!("/tasks/{second}/move");
    let (status, _, reply) = server.call("POST", &path, &worker, &start(3, ""));
    assert_eq!(
        (status, error_code(&reply)),
        (422, "invalid_request"),
        "{reply}"
    );
    let message = reply["error"]["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("{first} (src/lib.rs)"))
            && message.contains("--overlap"),
        "{message}"
    );
    let (status, _, reply) =
        server.call("POST", &path, &worker, &start(3, r#","max_in_progress":1"#));
    assert_eq!(
        reply["error"]["message"],
        json!(
            "1 task in progress; [pipeline] max_in_progress is 1 (0 = unlimited)"
        )
    );
    assert_eq!(status, 422);
    let (status, reply) = server.get(&format!("/tasks/{second}"), &worker);
    assert_eq!(
        (status, reply["task"]["status"].clone()),
        (200, json!("ready"))
    );

    let (status, _, task) = server.call(
        "POST",
        &path,
        &worker,
        &start(3, r#","overlap_reason":"the edits do not meet""#),
    );
    assert_eq!(status, 200, "{task}");
    assert_eq!(task["assignee"], "worker-1");
    let reason = "the edits do not meet";
    // Created, approved, moved to ready, started, claimed, overlapped.
    let (status, events) = server.get(&format!("/tasks/{second}/events"), &worker);
    assert_eq!(
        (status, events["events"].as_array().unwrap().len()),
        (200, 6)
    );
    let last = &events["events"].as_array().unwrap().last().unwrap();
    assert_eq!(
        (last["kind"].clone(), last["data"].clone()),
        (
            json!("overlap"),
            json!({"reason": reason, "with": [first], "paths": ["src/lib.rs"]})
        )
    );
    let (status, events) = server.get(&format!("/tasks/{first}/events"), &worker);
    let last = &events["events"].as_array().unwrap().last().unwrap();
    assert_eq!(
        (status, last["kind"].clone(), last["data"].clone()),
        (
            200,
            json!("overlap"),
            json!({"reason": reason, "with": [second], "paths": ["src/lib.rs"]})
        )
    );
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
        "/mail/send",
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

    let (status, body) = server.get("/status", &header(&root.join("src")));
    assert_eq!(status, 200);
    assert_eq!(body["project"]["name"], "proj");
    assert_eq!(body["project"]["root"], root.display().to_string());
    assert!(body["project_error"].is_null());

    let (status, body) = server.get("/project", &header(&root));
    assert_eq!((status, body["name"].as_str()), (200, Some("proj")));

    let other = home.path().join("other");
    std::fs::create_dir_all(other.join(".git")).unwrap();
    std::fs::create_dir_all(other.join("src")).unwrap();
    let (status, body) = server.get("/project", &header(&other.join("src")));
    assert_eq!((status, error_code(&body)), (403, "untrusted"));
    assert_eq!(
        body["error"]["message"].as_str().unwrap(),
        format!("not trusted: run `specdev init` in {}", other.display())
    );
    let (_, body) = server.get("/status", &header(&other.join("src")));
    assert!(body["project"].is_null());
    assert_eq!(
        body["project_error"].as_str().unwrap(),
        format!("not trusted: run `specdev init` in {}", other.display())
    );

    let outside = home.path().join("home");
    std::fs::create_dir(&outside).unwrap();
    let (status, body) = server.get("/project", &header(&outside));
    assert_eq!((status, error_code(&body)), (403, "untrusted"));
    assert_eq!(
        body["error"]["message"].as_str().unwrap(),
        format!(
            "not in a project: {} is not inside a git repository",
            outside.display()
        )
    );
    let (_, body) = server.get("/status", &header(&outside));
    assert!(body["project"].is_null());
    assert_eq!(
        body["project_error"].as_str().unwrap(),
        format!(
            "not in a project: {} is not inside a git repository",
            outside.display()
        )
    );

    let (status, body) = server.get("/project", "");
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
    let projects = || server.get("/status", "").1["cache"]["projects"].clone();

    assert_eq!(projects(), 0);

    // Resolving a project records it once, however often it is asked for.
    server.get("/status", &header(&roots[0]));
    server.get("/project", &header(&roots[0]));
    server.get("/project", &header(&roots[1]));
    assert_eq!(projects(), 2);

    let (status, _, body) =
        server.call("POST", "/project/reset", &header(&roots[0]), "");
    assert_eq!((status, body["name"].as_str()), (200, Some("one")));
    assert_eq!(projects(), 1);

    let other = home.path().join("other");
    let (status, _, body) =
        server.call("POST", "/project/reset", &header(&other), "");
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
            server.call("POST", "/code/stats", &header(dir), &body);
        (status, body)
    };
    let cache = || server.get("/status", "").1["cache"].clone();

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
    server.call("POST", "/project/reset", &header(&root), "");
    assert_eq!(cache()["files"], 0);
}

#[test]
fn shutdown_route_stops_the_server_and_removes_the_socket() {
    let home = tempfile::TempDir::new().unwrap();
    let mut server = Server::start(home.path());
    let (status, _, body) = server.call("POST", "/shutdown", "", "");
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

/// `POST /events/reindex` needs no headers. Without store settings it
/// names the missing store; on an unreachable one the store's error comes
/// back without the password. The server keeps serving and shuts down
/// cleanly either way, although its background reader fails the same way
/// on its own.
#[test]
fn events_reindex_names_a_missing_or_unreachable_store_and_the_server_stays_up() {
    let home = tempfile::TempDir::new().unwrap();
    let mut server = Server::start(home.path());
    let (status, _, reply) = server.call("POST", "/events/reindex", "", "");
    assert_eq!((status, error_code(&reply)), (503, "store_unconfigured"));
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("SURREALDB_HOST")
    );
    assert_eq!(server.get("/status", "").0, 200);
    server.terminate();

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
    let mut server = Server::start(home.path());
    let (status, _, reply) = server.call("POST", "/events/reindex", "", "");
    assert_eq!((status, error_code(&reply)), (502, "store"));
    let message = reply["error"]["message"].as_str().unwrap();
    assert!(!message.contains("not-a-real-secret"), "{message}");
    assert_eq!(server.get("/status", "").0, 200);
    server.terminate();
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
    assert_eq!(server.get("/status", "").0, 200);

    let Output { status, stderr, .. } = command(home.path()).output().unwrap();
    assert!(!status.success());
    let stderr = String::from_utf8_lossy(&stderr);
    assert!(stderr.contains("already running"), "{stderr}");
    assert_eq!(server.get("/status", "").0, 200, "first server unaffected");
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
    assert_eq!(winner.get("/status", "").0, 200);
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
fn requests_are_events_that_share_the_caller_s_request_and_session() {
    let home = tempfile::TempDir::new().unwrap();
    let server = Server::start(home.path());
    let headers = "specdev-session: s1\r\nspecdev-request: rabcdef2345\r\n";
    assert_eq!(server.get("/status", headers).0, 200);
    let (status, _, _) = server.call("POST", "/decide", "", "{not json");
    assert_eq!(status, 400);

    let log = call_log(home.path(), 2);
    assert_eq!(log.len(), 2, "{log:?}");
    let line = |path: &str| log.iter().find(|l| l["data"]["path"] == path).unwrap();
    let status_line = line("/status");
    assert_eq!(status_line["source"], "server");
    assert_eq!(status_line["kind"], "server.request");
    assert_eq!(status_line["v"], 1);
    assert_eq!(
        status_line["data"],
        json!({"method": "GET", "path": "/status", "status": 200})
    );
    assert_eq!(status_line["session"], "s1");
    assert_eq!(status_line["request"], "rabcdef2345");
    assert_eq!(status_line["outcome"], "ok");
    assert_eq!(status_line["summary"], "GET /status");
    assert!(status_line["ms"].is_u64());
    assert!(
        status_line["id"].as_str().is_some_and(|id| id.len() == 24),
        "{status_line}"
    );

    // No request id sent: a fresh one, so the request's own events still
    // join. A failure carries its code, and the body stays out.
    let decide = line("/decide");
    assert!(
        decide["request"]
            .as_str()
            .is_some_and(|id| id.starts_with('r') && id.len() == 11),
        "{decide}"
    );
    assert_eq!(decide["outcome"], "refused");
    assert_eq!(decide["error_code"], "bad_request");
    assert_eq!(decide["data"]["body_bytes"], 9);
    assert_eq!(decide["summary"], "POST /decide → 400 bad_request");
    assert!(!decide.to_string().contains("not json"), "{decide}");
}

#[test]
fn mail_operations_are_events_that_hold_no_body() {
    fn of_kind<'a>(log: &'a [Value], kind: &str) -> Vec<&'a Value> {
        log.iter().filter(|event| event["kind"] == kind).collect()
    }

    let home = tempfile::TempDir::new().unwrap();
    let root = trusted_project(home.path());
    let server = Server::start(home.path());
    let headers = format!(
        "specdev-root: {}\r\nspecdev-agent: orch\r\nspecdev-request: rabcdef2345\r\nspecdev-session: w3\r\n",
        root.display()
    );
    // Without a store every operation fails once its request was checked.
    let body = json!({
        "to": "coder", "subject": "a private subject", "body": "a private body",
    })
    .to_string();
    let (status, _, reply) = server.call("POST", "/mail/send", &headers, &body);
    assert_eq!((status, error_code(&reply)), (503, "store_unconfigured"));
    let (_, _, reply) = server.call(
        "POST",
        "/mail/send",
        &headers,
        r#"{"thread":"tabcde","to":"orch","kind":"note","body":"x"}"#,
    );
    assert_eq!(error_code(&reply), "store_unconfigured");
    let (_, _, reply) =
        server.call("POST", "/mail/close", &headers, r#"{"thread":"tabcde"}"#);
    assert_eq!(error_code(&reply), "store_unconfigured");

    let log = call_log(home.path(), 6);
    assert_eq!(log.len(), 6, "{log:?}");
    for event in &log {
        // Every event of a request shares what the request is.
        assert_eq!(event["source"], "server");
        assert_eq!(event["request"], "rabcdef2345");
        assert_eq!(event["session"], "w3");
        assert_eq!(event["actor"], "orch");
        assert_eq!(event["project"]["name"], "proj");
        assert!(!event.to_string().contains("a private"), "{event}");
    }

    let requests = of_kind(&log, "server.request");
    assert_eq!(requests.len(), 3, "{log:?}");
    // Lines are appended off the request path, so their order is not fixed:
    // the first send is found by its body's size, which the others lack.
    let first_send = requests
        .iter()
        .find(|event| event["data"]["body_bytes"] == body.len())
        .unwrap_or_else(|| panic!("{log:?}"));
    assert_eq!(
        first_send["data"],
        json!({"method": "POST", "path": "/mail/send", "status": 503, "body_bytes": body.len()})
    );
    assert_eq!(
        first_send["summary"],
        "POST /mail/send → 503 store_unconfigured"
    );

    // One event per operation, with lengths where prose was asked for.
    let create = of_kind(&log, "mail.create_thread")[0];
    assert_eq!(
        create["data"],
        json!({
            "thread": "", "message": "", "kind": "prompt",
            "body_chars": 14, "to": "coder", "subject_chars": 17,
        })
    );
    let post = of_kind(&log, "mail.post")[0];
    assert_eq!(
        post["data"],
        json!({
            "thread": "tabcde", "message": "", "kind": "note",
            "body_chars": 1, "to": "orch", "added": [],
        })
    );
    let close = of_kind(&log, "mail.close")[0];
    assert_eq!(close["data"], json!({"thread": "tabcde"}));
    for event in [create, post, close] {
        assert_eq!(event["outcome"], "error", "{event}");
        assert_eq!(event["error_code"], "store_unconfigured", "{event}");
    }
}

#[test]
fn call_log_off_writes_nothing() {
    let home = tempfile::TempDir::new().unwrap();
    let server = Server::start_with(home.path(), &[("SPECDEV_CALL_LOG", "0")]);
    assert_eq!(server.get("/status", "").0, 200);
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

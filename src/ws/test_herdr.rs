//! A fake herdr socket for `ws` tests: one connection per request, one JSON
//! line each way, like the real server. Tests answer each method from a
//! captured handler and inspect the recorded requests.

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{Value, json};
use specdev_herdr::Client;
use tempfile::TempDir;

pub struct FakeHerdr {
    dir: TempDir,
    socket: PathBuf,
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FakeHerdr {
    pub fn start(handler: impl Fn(&str, &Value) -> Value + Send + 'static) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("herdr.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&requests);
        let done = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        let _ =
                            stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let mut reader = BufReader::new(stream);
                        let mut line = String::new();
                        if reader.read_line(&mut line).is_err() {
                            continue;
                        }
                        let Ok(request) = serde_json::from_str::<Value>(&line)
                        else {
                            continue;
                        };
                        let id = request
                            .get("id")
                            .cloned()
                            .unwrap_or_else(|| json!("specdev"));
                        let method =
                            request["method"].as_str().unwrap_or("").to_owned();
                        let params =
                            request.get("params").cloned().unwrap_or(Value::Null);
                        seen.lock().unwrap().push((method.clone(), params.clone()));
                        let result = handler(&method, &params);
                        let mut stream = reader.into_inner();
                        let answer = json!({ "id": id, "result": result });
                        let _ = writeln!(stream, "{answer}");
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            dir,
            socket,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    pub fn client(&self) -> Client {
        let _ = &self.dir;
        Client::at(&self.socket)
    }

    pub fn methods(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|(method, _)| method.clone())
            .collect()
    }
}

impl Drop for FakeHerdr {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub fn pong() -> Value {
    json!({
        "type": "pong",
        "version": "0.9.5",
        "protocol": specdev_herdr::PROTOCOL,
        "capabilities": { "live_handoff": false },
    })
}

pub fn process_info(
    pane_id: &str,
    shell_pid: u32,
    foreground_pid: Option<u32>,
) -> Value {
    let fg = foreground_pid.unwrap_or(shell_pid);
    let processes = if let Some(pid) = foreground_pid {
        if pid == shell_pid {
            json!([{ "pid": pid, "name": "fish" }])
        } else {
            json!([{ "pid": pid, "name": "agent" }])
        }
    } else {
        json!([{ "pid": shell_pid, "name": "fish" }])
    };
    json!({
        "type": "pane_process_info",
        "process_info": {
            "pane_id": pane_id,
            "shell_pid": shell_pid,
            "foreground_process_group_id": fg,
            "foreground_processes": processes,
        },
    })
}

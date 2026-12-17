//! A minimal HTTP/1.1 client for `specdev-server` over its Unix socket,
//! std-only so the CLI carries no async runtime. One request per
//! connection (`Connection: close`); the response is read to EOF.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use specdev_api::routes::{ErrorBody, code};

use crate::Error;

/// Covers the server's default 30 s decide deadline plus a model load.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(90);

/// Attempts and pause for a `busy` server; the server asks for 1 s.
const BUSY_TRIES: u32 = 10;
const BUSY_WAIT: Duration = Duration::from_secs(1);

/// A retryable 503: the queue was full. Other 503s (model absent) won't
/// fix themselves by waiting.
fn is_busy(status: u16, body: &[u8]) -> bool {
    status == 503
        && serde_json::from_slice::<ErrorBody>(body)
            .is_ok_and(|ErrorBody { error }| error.code == code::BUSY)
}

#[derive(Clone)]
pub struct Client {
    socket: PathBuf,
    root: PathBuf,
    timeout: Duration,
    /// The caller's agent name, sent as `specdev-agent` (the mail routes).
    agent: Option<String>,
}

impl Client {
    /// The socket from `SPECDEV_SERVER_SOCKET` or `~/.specdev`, and this
    /// process's working directory as the project root header.
    pub fn from_env() -> Result<Self, Error> {
        Ok(Self {
            socket: specdev_api::paths::socket_path(),
            root: crate::trust::project_root()?,
            timeout: DEFAULT_TIMEOUT,
            agent: None,
        })
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// The same client with a different read and write timeout.
    pub fn with_timeout(self, timeout: Duration) -> Self {
        Self { timeout, ..self }
    }

    /// The same client calling as the named agent.
    pub fn with_agent(self, agent: String) -> Self {
        Self {
            agent: Some(agent),
            ..self
        }
    }

    /// The agent this client calls as, when set.
    pub fn agent(&self) -> &str {
        self.agent.as_deref().unwrap_or_default()
    }

    /// Whether something accepts connections on the socket.
    pub fn is_running(&self) -> bool {
        UnixStream::connect(&self.socket).is_ok()
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        self.call("GET", path, None)
    }

    pub fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, Error> {
        let body = serde_json::to_vec(body)
            .map_err(|err| Error::Output(err.to_string()))?;
        self.call("POST", path, Some(&body))
    }

    fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<T, Error> {
        // A full decide queue answers 503 `busy`: wait and retry a few
        // times, so several agents calling at once all get an answer.
        let mut tries = 0;
        let (status, body) = loop {
            let (status, reply) = self.exchange(method, path, body)?;
            tries += 1;
            if tries >= BUSY_TRIES || !is_busy(status, &reply) {
                break (status, reply);
            }
            std::thread::sleep(BUSY_WAIT);
        };
        if (200..300).contains(&status) {
            return serde_json::from_slice(&body).map_err(|err| {
                Error::Service(format!(
                    "specdev-server sent an unreadable response to {path}: {err}"
                ))
            });
        }
        Err(Error::Service(
            match serde_json::from_slice::<ErrorBody>(&body) {
                Ok(ErrorBody { error }) => {
                    format!("specdev-server: {} ({})", error.message, error.code)
                }
                Err(_) => {
                    format!("specdev-server answered HTTP {status} to {path}")
                }
            },
        ))
    }

    /// Send one request and return the status and (de-chunked) body.
    fn exchange(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), Error> {
        let mut stream = UnixStream::connect(&self.socket).map_err(|err| {
            match err.kind() {
                ErrorKind::NotFound | ErrorKind::ConnectionRefused => {
                    Error::Service(format!(
                        "specdev-server is not running (no server at {}); start it with `specdev service start`",
                        self.socket.display()
                    ))
                }
                _ => self.io_error(err),
            }
        })?;
        stream.set_read_timeout(Some(self.timeout))?;
        stream.set_write_timeout(Some(self.timeout))?;
        let root = self.root.to_str().ok_or_else(|| {
            Error::Usage(format!("{} is not valid UTF-8", self.root.display()))
        })?;
        let body = body.unwrap_or_default();
        let session = specdev_api::calllog::session(&self.root);
        // The call's request id: the server's events join the CLI call.
        let request = crate::calllog::request_id();
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{}: {root}\r\n{}: {session}\r\n{}: {request}\r\n",
            specdev_api::ROOT_HEADER,
            specdev_api::calllog::SESSION_HEADER,
            specdev_api::calllog::REQUEST_HEADER,
        );
        if method == "POST" {
            request.push_str("Content-Type: application/json\r\n");
        }
        if let Some(agent) = &self.agent {
            request
                .push_str(&format!("{}: {agent}\r\n", specdev_api::AGENT_HEADER));
        }
        request.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        stream
            .write_all(request.as_bytes())
            .and_then(|()| stream.write_all(body))
            .map_err(|err| self.io_error(err))?;
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .map_err(|err| self.io_error(err))?;
        parse_response(&response).ok_or_else(|| {
            Error::Service(format!(
                "specdev-server sent a malformed HTTP response to {path}"
            ))
        })
    }

    fn io_error(&self, err: std::io::Error) -> Error {
        match err.kind() {
            ErrorKind::WouldBlock | ErrorKind::TimedOut => Error::Service(format!(
                "specdev-server did not answer within {} s",
                self.timeout.as_secs_f32()
            )),
            _ => Error::Service(format!(
                "talking to specdev-server at {}: {err}",
                self.socket.display()
            )),
        }
    }
}

/// Status code and body of a complete HTTP/1.1 response.
fn parse_response(response: &[u8]) -> Option<(u16, Vec<u8>)> {
    let split = response.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&response[..split]).ok()?;
    let body = &response[split + 4..];
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    let chunked = head.lines().skip(1).any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("transfer-encoding")
                && value.trim().eq_ignore_ascii_case("chunked")
        })
    });
    let body = if chunked {
        dechunk(body)?
    } else {
        body.to_vec()
    };
    Some((status, body))
}

fn dechunk(mut data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = data.windows(2).position(|w| w == b"\r\n")?;
        let size_text = std::str::from_utf8(&data[..line_end]).ok()?;
        let size_text = size_text.split(';').next()?.trim();
        let size = usize::from_str_radix(size_text, 16).ok()?;
        data = &data[line_end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(data.get(..size)?);
        data = data.get(size + 2..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_chunked_responses() {
        let plain = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}";
        assert_eq!(parse_response(plain), Some((200, b"{}".to_vec())));
        let chunked = b"HTTP/1.1 503 Service Unavailable\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
        assert_eq!(parse_response(chunked), Some((503, b"{\"a\":1}".to_vec())));
        assert_eq!(parse_response(b"garbage"), None);
    }

    #[test]
    fn only_a_full_queue_is_retried() {
        let busy = br#"{"error":{"code":"busy","message":"busy; retry later"}}"#;
        let model = br#"{"error":{"code":"model_unavailable","message":"no"}}"#;
        assert!(is_busy(503, busy));
        assert!(!is_busy(503, model));
        assert!(!is_busy(500, busy));
        assert!(!is_busy(503, b"not json"));
    }

    #[test]
    fn a_client_with_an_agent_sends_the_agent_header() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("server.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let read = stream.read(&mut buf).unwrap();
            let request = String::from_utf8_lossy(&buf[..read]).to_string();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}")
                .unwrap();
            request
        });
        let client = Client {
            socket,
            root: dir.path().to_path_buf(),
            timeout: Duration::from_secs(5),
            agent: Some("tui".into()),
        };
        let _: serde_json::Value = client.get("/mail/threads").unwrap();
        let request = server.join().unwrap();
        assert!(request.contains("\r\nspecdev-agent: tui\r\n"), "{request}");
    }
}
